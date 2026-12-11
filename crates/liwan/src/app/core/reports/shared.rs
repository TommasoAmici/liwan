use crate::utils::duckdb::ParamVec;
use crate::utils::timestamp::SqlTimestamp;
use anyhow::{Result, bail};

use super::{DateRange, Dimension, DimensionFilter, FilterType, Metric};

/// Scan each requested range separately so DuckDB can prune the history between ranges.
///
/// `columns` is the set of event columns every report in the query reads; the
/// projection is explicit so a report never depends on DuckDB pruning `*`.
pub(super) fn range_events_sql(ranges: &[DateRange], params: &mut ParamVec<'_>, columns: &[&str]) -> String {
    let mut selected: Vec<&str> = Vec::new();
    for column in columns {
        if !selected.contains(column) {
            selected.push(column);
        }
    }
    let projection = selected.join(", ");

    ranges
        .iter()
        .enumerate()
        .map(|(index, range)| {
            params.push(SqlTimestamp(range.start));
            params.push(SqlTimestamp(range.end));
            format!(
                "select {index} as range_idx, {projection} from events
                 where created_at >= ?::timestamp and created_at < ?::timestamp"
            )
        })
        .collect::<Vec<_>>()
        .join(" union all ")
}

/// The event columns a report reads, including the ones its filters and
/// dimension reference. Duplicates are removed by [`range_events_sql`].
pub(super) fn report_columns(
    base: &[&'static str],
    dimension: Option<Dimension>,
    filters: &[DimensionFilter],
) -> Vec<&'static str> {
    let mut columns = base.to_vec();
    if let Some(dimension) = dimension {
        columns.extend(dimension_columns(dimension));
    }
    for filter in filters {
        columns.extend(dimension_columns(filter.dimension));
    }
    columns
}

fn dimension_columns(dimension: Dimension) -> &'static [&'static str] {
    match dimension {
        Dimension::Url => &["fqdn", "path"],
        Dimension::UrlEntry | Dimension::UrlExit => &["fqdn", "path", "time_from_last_event", "time_to_next_event"],
        Dimension::Path => &["path"],
        Dimension::Fqdn => &["fqdn"],
        Dimension::Referrer => &["referrer"],
        Dimension::Platform => &["platform"],
        Dimension::Browser => &["browser"],
        Dimension::Mobile => &["mobile"],
        Dimension::Country | Dimension::City => &["country", "city"],
        Dimension::UtmSource => &["utm_source"],
        Dimension::UtmMedium => &["utm_medium"],
        Dimension::UtmCampaign => &["utm_campaign"],
        Dimension::UtmContent => &["utm_content"],
        Dimension::UtmTerm => &["utm_term"],
        Dimension::ScreenWidth => &["screen_width"],
        Dimension::Orientation => &["orientation"],
        Dimension::Property => &["properties"],
    }
}

pub(super) const SESSION_DURATION_SQL: &str = "interval '30 minutes'";

pub(super) fn measured_duration_sql(alias: &str) -> String {
    format!(
        "extract(epoch from case
            when {alias}.time_to_next_event between interval '0 seconds' and {SESSION_DURATION_SQL}
                then {alias}.time_to_next_event
            when {alias}.exited_at between {alias}.created_at and {alias}.created_at + {SESSION_DURATION_SQL}
                then {alias}.exited_at - {alias}.created_at
        end)"
    )
}

pub(super) fn metric_sample_count_sql(metric: Metric, alias: &str) -> String {
    match metric {
        Metric::BounceRate => format!(
            "count(*) filter (where {alias}.time_from_last_event is null or {alias}.time_from_last_event > {SESSION_DURATION_SQL})"
        ),
        Metric::AvgTimeOnSite => format!("count({})", measured_duration_sql(alias)),
        _ => "null::ubigint".to_string(),
    }
}

pub(super) fn build_filter_clause(filters: &[DimensionFilter]) -> Result<(String, ParamVec<'_>)> {
    let mut params = ParamVec::new();

    if filters.is_empty() {
        return Ok((String::new(), params));
    }

    let filter_clauses = filters
        .iter()
        .map(|filter| {
            if filter.dimension == Dimension::Property {
                params.push(filter.key.clone());
            }

            let filter_value = match (filter.value.clone(), filter.filter_type, filter.inversed.unwrap_or(false)) {
                (Some(value), filter_type, inversed) => {
                    params.push(value);

                    let strict = filter.strict.unwrap_or(false);
                    // `like` and `ilike` turn '%' and '_' into wildcards. Strict filters
                    // match their value literally, so use comparisons and string
                    // functions that take the column as an argument instead. As before,
                    // non-strict filters are case-insensitive and strict ones are not.
                    let mut sql = match (filter_type, strict) {
                        (FilterType::Equal, false) => "{col} ilike ?".to_owned(),
                        (FilterType::Equal, true) => "{col} = ?".to_owned(),
                        (FilterType::Contains, false) => "{col} ilike '%' || ? || '%'".to_owned(),
                        (FilterType::Contains, true) => "strpos({col}, ?) > 0".to_owned(),
                        (FilterType::StartsWith, false) => "{col} ilike ? || '%'".to_owned(),
                        (FilterType::StartsWith, true) => "starts_with({col}, ?)".to_owned(),
                        (FilterType::EndsWith, false) => "{col} ilike '%' || ?".to_owned(),
                        (FilterType::EndsWith, true) => "ends_with({col}, ?)".to_owned(),
                        _ => bail!("Invalid filter type for value"),
                    };

                    if inversed {
                        // A NULL column makes the predicate NULL, so the row is dropped.
                        // `is not true` keeps the inversion but includes those rows.
                        sql = format!("{sql} is not true");
                    }
                    sql
                }
                (None, FilterType::IsNull, false) => "{col} is null".into(),
                (None, FilterType::IsNull, true) => "{col} is not null".into(),
                (None, FilterType::IsTrue, false) => "{col} is true".into(),
                (None, FilterType::IsTrue, true) => "{col} is not true".into(),
                (None, FilterType::IsFalse, false) => "{col} is false".into(),
                (None, FilterType::IsFalse, true) => "{col} is not false".into(),
                _ => bail!("Invalid filter type for value"),
            };

            if filter.dimension == Dimension::Mobile
                && !(filter.filter_type == FilterType::IsFalse || filter.filter_type == FilterType::IsTrue)
            {
                bail!("Invalid filter type for boolean dimension");
            }

            if filter.dimension != Dimension::Mobile
                && (filter.filter_type == FilterType::IsFalse || filter.filter_type == FilterType::IsTrue)
            {
                bail!("Invalid filter type for string dimension");
            }

            let with_column = |column: &str| filter_value.replace("{col}", column);
            Ok(match filter.dimension {
                Dimension::Url => with_column("concat(fqdn, path)"),
                Dimension::UrlEntry => format!(
                    "(time_from_last_event is null or time_from_last_event > {SESSION_DURATION_SQL}) and {}",
                    with_column("concat(fqdn, path)")
                ),
                Dimension::UrlExit => format!(
                    "(time_to_next_event is null or time_to_next_event > {SESSION_DURATION_SQL}) and {}",
                    with_column("concat(fqdn, path)")
                ),
                Dimension::Path => with_column("path"),
                Dimension::Fqdn => with_column("fqdn"),
                Dimension::Referrer => with_column("referrer"),
                Dimension::Platform => with_column("platform"),
                Dimension::Browser => with_column("browser"),
                Dimension::Mobile => with_column("mobile"),
                Dimension::Country => with_column("country"),
                Dimension::City => with_column("city"),
                Dimension::UtmSource => with_column("utm_source"),
                Dimension::UtmMedium => with_column("utm_medium"),
                Dimension::UtmCampaign => with_column("utm_campaign"),
                Dimension::UtmContent => with_column("utm_content"),
                Dimension::UtmTerm => with_column("utm_term"),
                Dimension::ScreenWidth => with_column("screen_width"),
                Dimension::Orientation => with_column("orientation"),
                Dimension::Property if filter.filter_type == FilterType::IsNull => format!(
                    "map_contains(properties, ?) is {}true",
                    if filter.inversed.unwrap_or(false) { "" } else { "not " }
                ),
                Dimension::Property if filter.inversed.unwrap_or(false) => {
                    // A missing key or NULL properties map yields NULL from map_extract_value.
                    // Inverting a NULL predicate would drop the event; treat it as a match.
                    format!("coalesce({}, true)", with_column("map_extract_value(properties, ?)"))
                }
                Dimension::Property => with_column("map_extract_value(properties, ?)"),
            })
        })
        .collect::<Result<Vec<String>>>()?;

    Ok((format!("and ({})", filter_clauses.join(" and ")), params))
}

pub(super) fn metric_aggregate_sql(metric: Metric, alias: &str) -> String {
    match metric {
        Metric::Views => format!("count({alias}.created_at)"),
        Metric::UniqueVisitors => format!("count(distinct {alias}.visitor_group_id)"),
        Metric::BounceRate => format!(
            "coalesce(
                avg(({alias}.time_to_next_event is null or {alias}.time_to_next_event > {SESSION_DURATION_SQL})::integer)
                    filter (where {alias}.time_from_last_event is null or {alias}.time_from_last_event > {SESSION_DURATION_SQL}),
                1
            )"
        ),
        Metric::AvgTimeOnSite => format!("coalesce(avg({}), 0)", measured_duration_sql(alias)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounce_rate_counts_only_session_entries() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "create table events as
             select name, previous_seconds * interval '1 second' as time_from_last_event,
                 next_seconds * interval '1 second' as time_to_next_event
             from (values
                 ('mixed', null, null), ('mixed', 1801, 1800), ('mixed', 1801, 1801),
                 ('mixed', 1800, null), ('mixed', 0, null),
                 ('no entries', 0, null), ('no entries', 1800, 1801),
                 ('not bounced', null, 0)
             ) durations(name, previous_seconds, next_seconds)",
        )
        .unwrap();
        let aggregate = metric_aggregate_sql(Metric::BounceRate, "sd");
        let samples = metric_sample_count_sql(Metric::BounceRate, "sd");
        let query = format!("select name, {aggregate}, {samples} from events sd group by name order by name");
        let rows = conn
            .prepare(&query)
            .unwrap()
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?, row.get::<_, u64>(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![("mixed".into(), 2.0 / 3.0, 3), ("no entries".into(), 1.0, 0), ("not bounced".into(), 0.0, 1)]
        );

        let empty = conn
            .query_row(&format!("select {aggregate}, {samples} from events sd where false"), [], |row| {
                Ok((row.get::<_, f64>(0)?, row.get::<_, u64>(1)?))
            })
            .unwrap();
        assert_eq!(empty, (1.0, 0));
    }

    #[test]
    fn property_presence_handles_null_and_empty_maps() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        for (inversed, expected) in [(false, vec![0, 1, 2]), (true, vec![3, 4])] {
            let filters = [DimensionFilter {
                dimension: Dimension::Property,
                key: Some("plan".into()),
                filter_type: FilterType::IsNull,
                inversed: Some(inversed),
                strict: None,
                value: None,
            }];
            let (clause, params) = build_filter_clause(&filters).unwrap();
            let query = format!(
                "select id from (values
                    (0, null::map(varchar, varchar)),
                    (1, map()),
                    (2, map(['other'], ['value'])),
                    (3, map(['plan'], ['pro'])),
                    (4, map(['plan'], ['']))
                 ) events(id, properties) where true {clause} order by id"
            );
            let values = conn
                .prepare(&query)
                .unwrap()
                .query_map(duckdb::params_from_iter(params), |row| row.get::<_, i32>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(values, expected);
        }
    }

    #[test]
    fn inversed_property_value_filter_includes_events_without_property() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        let filters = [DimensionFilter {
            dimension: Dimension::Property,
            key: Some("plan".into()),
            filter_type: FilterType::Equal,
            inversed: Some(true),
            strict: None,
            value: Some("pro".into()),
        }];
        let (clause, params) = build_filter_clause(&filters).unwrap();
        let query = format!(
            "select id from (values
                (0, map(['plan'], ['pro'])),
                (1, null::map(varchar, varchar))
             ) events(id, properties) where true {clause} order by id"
        );
        let values = conn
            .prepare(&query)
            .unwrap()
            .query_map(duckdb::params_from_iter(params), |row| row.get::<_, i32>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(values, vec![1]);
    }

    #[test]
    fn inversed_value_filters_include_null_columns() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        for (inversed, expected) in [(false, vec![1]), (true, vec![2])] {
            let filters = [DimensionFilter {
                dimension: Dimension::Path,
                key: None,
                filter_type: FilterType::Equal,
                inversed: Some(inversed),
                strict: None,
                value: Some("/a".into()),
            }];
            let (clause, params) = build_filter_clause(&filters).unwrap();
            let query = format!(
                "select id from (values
                    (1, '/a'),
                    (2, null)
                 ) events(id, path) where true {clause} order by id"
            );
            let values = conn
                .prepare(&query)
                .unwrap()
                .query_map(duckdb::params_from_iter(params), |row| row.get::<_, i32>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(values, expected);
        }
    }

    #[test]
    fn strict_value_filters_treat_wildcards_as_literals() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        for (filter_type, value, expected) in [
            (FilterType::Equal, "/100%", vec![1]),
            (FilterType::Contains, "%", vec![1]),
            (FilterType::Contains, "_", vec![3, 5]),
            (FilterType::StartsWith, "/100%", vec![1]),
            (FilterType::EndsWith, "%", vec![1]),
            (FilterType::EndsWith, "_", vec![5]),
        ] {
            let filters = [DimensionFilter {
                dimension: Dimension::Path,
                key: None,
                filter_type,
                inversed: None,
                strict: Some(true),
                value: Some(value.into()),
            }];
            let (clause, params) = build_filter_clause(&filters).unwrap();
            let query = format!(
                "select id from (values
                    (1, '/100%'), (2, '/100USD'), (3, '/100_X'), (4, '/100XYZ'), (5, '/100_')
                 ) events(id, path) where true {clause} order by id"
            );
            let values = conn
                .prepare(&query)
                .unwrap()
                .query_map(duckdb::params_from_iter(params), |row| row.get::<_, i32>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(values, expected, "{filter_type:?} with literal {value:?}");
        }
    }

    #[test]
    fn measured_duration_handles_boundaries_and_fallbacks() {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        let query = format!(
            "select {} from (
                select '2026-01-01'::timestamp as created_at,
                    next_seconds * interval '1 second' as time_to_next_event,
                    '2026-01-01'::timestamp + exit_seconds * interval '1 second' as exited_at
                from (values
                    (0, null), (1800, null), (60, 120),
                    (null, 90), (-1, 90), (1801, 90),
                    (null, 0), (null, 1800),
                    (null, null), (null, -1), (null, 1801)
                ) durations(next_seconds, exit_seconds)
            ) sd",
            measured_duration_sql("sd")
        );
        let values = conn
            .prepare(&query)
            .unwrap()
            .query_map([], |row| row.get::<_, Option<f64>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            values,
            vec![
                Some(0.0),
                Some(1800.0),
                Some(60.0),
                Some(90.0),
                Some(90.0),
                Some(90.0),
                Some(0.0),
                Some(1800.0),
                None,
                None,
                None
            ]
        );
    }
}
