# Changelog

All notable changes to this project will be documented in this file.

<!--
The format is roughly based on the output of `git-cliff` and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

- Types of changes
  - `⚠️ Breaking Changes`
  - `🚀 Features`
  - `🐛 Bug Fixes`
  - `📚 Documentation`
  - `⚡ Performance`
  - `🛡️ Security`

Since this is not a library, this changelog focuses on the changes that are relevant to the end-users. For a detailed list of changes, see the commit history, which adheres to [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/). New releases are created automatically when a new tag is pushed (Commit message: chore(release): vX.X.X).
-->

## [v1.12.2] - 2026-12-17

### Bug Fixes

- Fixed pages opened from a dashboard link losing their interactive controls,
  which could make the sign-in form put your username and password in the
  address bar instead of signing you in.

## [v1.12.1] - 2026-12-11

### Bug Fixes

- Exact and inversed report filters now include events with empty fields, and
  an exact match no longer treats `%` and `_` as wildcards.
- Funnel steps now match paths literally, so a path containing `%` or `_` counts
  only the page you named.
- Empty periods in a graph now show the same bounce rate as a period with no
  sessions instead of zero.
- Session and visit durations are no longer lost when a pageview arrives long
  after the previous one.

#### Accounts and teams

- A username with different capitalization now updates your account, adds you
  to a team, and revokes your sessions just like the lowercase spelling.
- You can no longer leave your instance without an administrator by changing
  the last administrator's role.
- Finishing setup no longer gets stuck when the setup step reads your account
  details again.
- Invalid usernames now show a clear error when creating an account or finishing
  setup, instead of a server error.

#### Projects and entities

- Renaming a project or entity and changing its memberships now succeed or fail
  together, so a failed membership change no longer leaves a half-saved rename.
- Repeating a project or entity id in a membership list no longer fails the
  whole change.
- Creating an entity now shows the projects you assigned to it in the reply.
- Deleting and recreating an entity no longer restores its old collection
  settings.

#### Visitors and client addresses

- Visitors seen through dual-stack proxies are counted once, whether their
  address is written as IPv4 or IPv6.
- Client addresses that include a port in `Forwarded` or `X-Forwarded-For` are
  now read correctly, and one unparsable hop no longer hides the real visitor.
- Loopback addresses are no longer recorded as visitor addresses.

#### Administration

- Deleting a missing team or revoking a missing user's sessions now reports not
  found instead of success, and resetting a missing user's password reports not
  found instead of a bad request.
- API key names are limited by characters rather than bytes, so non-Latin names
  of the same length are accepted.

#### Session durations

- Pageviews sent with session tracking off no longer gain session durations.
  Existing events keep their recorded durations; the one-time database update
  runs when Liwan starts.
- Pruning old events no longer leaves session timing that points at deleted
  pageviews.
- A pruning preview now reports the same numbers as applying the prune.

### Security

- External sign-in no longer accepts private or loopback addresses as the
  identity provider's key endpoint, including IPv6 link-local and `localhost`.
  Liwan no longer fetches an internal address while a provider is being set up.
- Changing your password now disconnects your AI agents. Revoking all sessions
  also revokes their tokens, whichever capitalization of your username you use.
- An expired or malformed refresh token no longer signs you out of the dashboard
  or disconnects your other agents. Refreshing a token now requires the client
  identity, and replaying a rotated token still revokes the token family.
- The setup token stops working as soon as any account exists, including one
  created from the command line or through single sign-on.

## [v1.12.0] - 2026-12-10

### Features

- Connect an AI agent to Liwan over MCP at `<your-liwan-url>/mcp`. Your agent
  opens the browser so you can sign in and approve the connection, then gets
  its own access token through a local callback; there is no key to copy.
  Agents get tools for reports, projects, entities, funnels, campaign links,
  your account, and administration, with the same permissions you have in the
  dashboard. Signing out of the dashboard disconnects your agents as well, and
  you can sign out one agent from *Settings > My Account > Sessions*.

## [v1.11.0] - 2026-12-01

### Features

- Manage your display name, see and revoke signed-in sessions, and delete your
  account from the settings.
- Set `duckdb.checkpoint_threshold` (`LIWAN_DUCKDB_CHECKPOINT_THRESHOLD`) to
  checkpoint automatically when the write-ahead log reaches a size, and set
  `duckdb.temp_directory` (`LIWAN_DUCKDB_TEMP_DIRECTORY`) and
  `duckdb.max_temp_directory_size` (`LIWAN_DUCKDB_MAX_TEMP_DIRECTORY_SIZE`) to
  choose where large queries spill to disk.

### Bug Fixes

- Opening settings and project dashboards no longer flashes a loading state.

### Security

- A project you are not allowed to see now returns the same "not found" page as
  a project that does not exist. Before, a signed-out visitor could use the
  difference to learn whether a private project exists.
- A failed sign-in now takes the same time whether or not the username exists,
  so the login form no longer reveals which names have an account.
- Dashboard pages now send a Content Security Policy that only allows scripts,
  frames, and connections from Liwan itself, plus favicons from DuckDuckGo. A
  script injected into a page no longer runs.

## [v1.10.0] - 2026-11-25

### ⚠️ Breaking Changes

- `session_duration` (`LIWAN_SESSION_DURATION`) no longer accepts months or
  years. Use a fixed duration such as `30d`; the value must be between one hour
  and 365 days.

### Features

- Compare a project dashboard's date range with the *Previous period*, *Last
  week*, *Last year*, or a *Custom date…* you pick. Graphs, summary metrics, and
  breakdowns show both periods, and the comparison stays off until you choose
  one.
- The live visitor count in the project header now opens *Pages*, which shows
  how many visitors are on each page right now. It counts the last page each
  visitor viewed in the past five minutes.
- Breakdown cards page through their rows six at a time, with previous and next
  buttons.
- The dashboard has a new layout, and the world map zooms and pans.
- Liwan now uses the Google Sans Flex typeface, and the brand icons include
  Microsoft Edge and Windows.
- Set `duckdb.checkpoint_interval` (`LIWAN_DUCKDB_CHECKPOINT_INTERVAL`) to
  checkpoint the event database at an interval, for example `"5m"`. Checkpoints
  are off by default, and `"0s"` keeps them off.

### Bug Fixes

- Session and visit durations are now right when two pageviews share a
  timestamp.
- Property filters that check whether a property is set now match events sent
  without any properties.
- Report graphs and daily visitor grouping no longer shift by an hour when the
  clocks change for daylight saving time.
- Location lookups keep working while the MaxMind database is being updated, and
  a failed update is retried.

### Other

- Liwan now bundles DuckDB 2.0.1. Databases created by earlier versions keep
  working without changes, and rewriting their storage format stays optional:
  stop Liwan and run `liwan upgrade-duckdb`. The command leaves an up-to-date
  database alone, keeps the original as a `.old` backup when it converts one,
  and a converted database does not open in a release that bundles the older
  engine.

## [v1.9.0] - 2026-11-20

### Features

- `upgrade-duckdb` rewrites the event database into the storage format Liwan
  now uses. Updating Liwan does not convert anything by itself, and databases
  created by earlier versions keep working without the conversion. Stop Liwan
  before running it; the original is kept beside the converted database with an
  `.old` suffix. The conversion is one-way, so a converted database does not
  open in a Liwan release that bundles the older engine.
- Ingesting events no longer slows down as daily traffic grows. Recorded events
  and reports are unchanged.
- Projects have a *UTM tags* screen. Save the tagged links you use for a
  campaign, see the pageviews and unique visitors each one brought in for the
  selected range, and open the report filtered to that tag. Administrators add,
  edit, and delete tags; anyone who can view the project sees them and their
  traffic.
- Projects have a *Funnels* screen. Build a funnel from pages and custom events
  and see how many visitor groups reached each step and where they dropped off
  for the selected range and filters. Administrators define the funnels; anyone
  who can view the project sees the results. Counts are visitor groups, which
  reset once a day.
- Administrators can change the order of projects on the home page in
  *Settings > Projects* with the up and down buttons. The order applies to every
  project list, and existing installs keep the order they have today.
- The funnel editor now suggests the custom events seen in the selected range,
  and still accepts a name that has not appeared yet.
- Saved funnels now sit in a sidebar beside the report on the *Funnels* screen.
  On narrow screens, choose the funnel from the *Funnel* menu.
- The filters you set on a project dashboard are kept in the page address, so
  refreshing keeps them and a shared link opens the same view.
- The UTM tag editor now explains what each field is for.

### Bug Fixes

- Fixed automatic MaxMind database updates failing when the download metadata
  contained numeric timestamps.

### Other

- Liwan now bundles DuckDB 2.0. Databases created by earlier versions keep
  working without changes.
- `upgrade-duckdb` now reads the converted database back before replacing the
  original and reports how the file size changed.

## [v1.8.2] - 2026-10-29

### Bug Fixes

- Fixed automatic MaxMind database updates failing when metadata contains numeric timestamps.

## [v1.8.1] - 2026-10-23

### Security

- Updated TLS root certificates to remove distrusted eMudhra certificate authorities and updated `zip` following a reported CVE. Neither issue is known to affect Liwan directly.

### Other

- Updated other Rust and JavaScript dependencies.

## [v1.8.0] - 2026-10-17

### ⚠️ Breaking Changes

- Direct per-user project assignments no longer grant access. Reassign users to teams to restore private-project access.
- The tracker npm package is moving from `liwan-tracker` to `@liwan.dev/tracker`. Update package dependencies and imports. The old package remains available but will not receive new releases.

### Features

- Bounce-rate and average-time metrics now omit low-sample values from summary cards and breakdowns, with configurable minimum counts under `[limits]`.
- Added support for custom events
- Added support for custom properties
- Added tracker-wide custom properties and a hook to customize events before sending them
- Added authenticated batch event ingestion endpoint
- Added API key management UI
- Added a configurable maximum session duration
- Added drag-to-select custom date ranges on project graphs with automatic resolution and double-click undo
- Added selectable hourly, daily, weekly, and monthly dashboard graph intervals
- Added left and right arrow keyboard shortcuts for navigating dashboard date ranges
- Added teams for assigning project read access to groups of users
- Added internal project visibility for all signed-in users
- Added automatic team assignment for new SSO accounts
- Added support for hosting Liwan under a sub-path in `base_url`
- Added configurable dashboard footer links and custom HTML in the page head
- Various UI improvements and tweaks, no longer using PicoCSS

## [v1.7.0] - 2026-09-13

### ⚠️ Breaking Changes

Client IP detection now defaults to `X-Forwarded-For` from IPv4 and IPv6 loopback proxies only. Use `trusted_headers` (`LIWAN_TRUSTED_HEADERS`) to configure different headers and `trusted_proxies` (`LIWAN_TRUSTED_PROXIES`) to configure other proxy addresses or networks.

For Docker deployments where the reverse proxy connects to Liwan through a Docker bridge, add the bridge subnet to `trusted_proxies`, for example `trusted_proxies = ["172.17.0.0/16"]`. If only trusted systems can connect to Liwan over an isolated network, you can set `trusted_proxies = "*"` instead.

Without this configuration, forwarded client addresses from these proxies are ignored. This affects visitor grouping, GeoIP lookup, and rate limits for login and event requests. See the [configuration reference](https://liwan.dev/reference/configuration/) for details.

### Features

- Added external authentication with OpenID Connect, Google, and Microsoft Entra ID, including optional user creation and provider access restrictions
- Improved visit duration accuracy by tracking page exits
- Added client IP header presets for Akamai, Cloudflare, CloudFront, Fastly, and Fly
- Added GeoIP header mappings and presets for Akamai, Cloudflare, CloudFront, Netlify, and Vercel, with MaxMind results taking precedence when available
- Added `*` support for `trusted_proxies` to trust forwarding headers from any direct peer
- Tracker requests now avoid CORS preflight requests by sending JSON as `text/plain` and the event API accepts tracker JSON regardless of content type

### Security

- Added configurable resource limits for reports
- Rate limits now use configured client IP headers when requests come from a trusted reverse proxy
- Onboarding tokens are now validated in constant time and consumed atomically when creating the initial administrator

### Other

- Removed the redundant `use_forward_headers` option

## [v1.6.0] - 2026-06-20

### Features

- Added global and per-entity collection settings for visitor grouping, geolocation detail, session metrics, UTM parameters, and data retention
- Added ingest drop rules to discard matching events before they are stored
- Added project display settings to show or hide metrics and dimensions per project
- Added unlisted project visibility
- Added a pruning tool to apply retention and collection settings to historical data

### Bug Fixes

- Fixed bounce rate deltas so lower bounce rates are shown as an improvement
- Fixed the account settings form to avoid React form action runtime errors
- Fixed some crawler user-agents that were not being filtered out correctly
- Tracking snippets now use the configured `base_url` instead of the current browser origin

### Other

- Renamed the internal `visitor_id` event column to `visitor_group_id` to better describe how repeat visits are grouped
- Existing installs are migrated automatically with collection settings that preserve the previous default behavior
- Updated to the latest version of DuckDB (1.5.4)

## [v1.5.0] - 2026-06-15

### Features

- Added new `trusted_headers`, `trusted_proxies`, and `use_forward_headers` config options
- Added new entry page and exit page dimensions
- Added new screen width and orientation dimensions
- New timezone-aware graphs with improved accuracy

### Bug Fixes

- Fixed error when both `listen` and `port` config options are set
- Added retry logic when opening the DuckDB database to handle potential locking issues on startup (e.g. when the database is being updated by another process or when using a shared network drive)
- Fixed an issue where users with invalid session tokens would show up in the UI as logged in

### Other

- Events are now rate-limited to 2 per second (with a burst of up to 10)
- Added `?ref` / `?referrer` / `?source` as fallbacks for UTM source
- UTM parameters are now extracted on the server side
- Updated to the latest version of DuckDB (1.5.2)
- Improved filtering out invalid referrers
- Improved world map rendering & graph for bounce rate metric
- Improved UI error messages / loading states

## [v1.4.0] - 2026-03-14

- Updated to the latest version of DuckDB (1.5.0)
- GeoIP database now automatically reloads if it has been updated on disk / fixed an issue where the GeoIP database would not be updated on the first boot
- Switched to using `axum` as the web framework and `ua-parser` for user-agent parsing
- Added new `listen` configuration option to specify the address and port to listen on (can be a socket address or just a port number). The old `port` option is still supported for backwards compatibility.
- Some small UI improvements and optimizations
- Container image is now based on `distroless`

**⚠️ The container now runs as a non-root user (UID 1000)!**  
If you map a folder to `/data` and encounter permission issues, ensure it’s owned by UID `1000` (e.g. `chown 1000:1000 ./data`) or has appropriate permissions (e.g. `chmod 777 ./data`). You can also override the UID used by Liwan when starting the container by setting the `--user` flag (e.g. `docker run --user 0 ...` to keep the old behavior).

## [v1.3.0] - 2025-10-12

- Updated to the latest version of DuckDB (1.4)
- Graceful shutdown on SIGINT and SIGTERM
- `X86-64-v3` is now the default target architecture for `x86_64` Linux builds

## [v1.2.1] - 2025-06-21

- Full dimension values are now shown when hovering over the dimension in the table
- Updated dependencies & switched to the upstream of DuckDB
- Now using Jemalloc as the default memory allocator for improved performance and memory usage

## [v1.2.0] - 2025-05-19

- Liwan has been relicensed under the terms of the **Apache-2.0** license (this also applies to all previous versions)
- Updated to the latest version of DuckDB (1.2)
- Updated list of referrer spammers, user-agents and site icons
- Ellipsis for long URLs in the UI
- Overall performance improvements and memory usage optimizations

## [v1.1.1] - 2025-05-19

- Force duckdb to always checkpoint the database after shutting down. This is required for upgrading to the latest version of duckdb in liwan 1.2, which has issues loading the old checkpoint files when using musl libc.

## [v1.1.0] - 2024-12-28

- Improved query caching to prevent unnecessary database queries
- Added Country Code to Google Referrer URLs
- Improved Multi-User Support (Non-admin users can now be granted access to specific projects)

## [v1.0.0] - 2024-12-06

### Features

- **UTM parameters**: Added support for UTM parameters. You can filter and search by UTM source, medium, campaign, content, and term. ([#13](https://github.com/explodingcamera/liwan/pull/13))
- **New Date Ranges**: Fully reworked date ranges. Data is more accurate and consistent now, and you can move to the next or previous time range. Also includes some new time ranges like `Week to Date` and `All Time`. You can now also select a custom date range to view your data. ([97cdfce](https://github.com/explodingcamera/liwan/commit/97cdfce509ed2fd2fd74b23c73726a5e01b7b288), [391c580](https://github.com/explodingcamera/liwan/commit/391c580c926e2b4ca250e08bbe725210774d99b2))
- **UI Improvements**: A lot of small improvements to the UI for better polish and usability.
- **New Metrics**: Added new metrics: `Bounce Rate`, `Average Time on Page` ([97cdfce](https://github.com/explodingcamera/liwan/commit/97cdfce509ed2fd2fd74b23c73726a5e01b7b288))
- **Favicons can be disabled**: You can now disable fetching favicons from DuckDuckGo (`config.toml` setting: `disable_favicons`) ([2100bfe](https://github.com/explodingcamera/liwan/commit/2100bfe6ba868b59d2b383220f22b0dbf23a6712))
- **New Graphs**: Graphs are now custom-built using d3 directly to improve performance and flexibility. ([eb1415d](https://github.com/explodingcamera/liwan/commit/eb1415d6bdf6d3be9509b0b4fa743b6f112b2c0a))

### Bug Fixes

- Fixed a potential panic when entities are not found in the database ([`31405a7`](https://github.com/explodingcamera/liwan/commit/31405a721dc5c5493098e211927281cca7816fec))
- Fixed issues with the `Yesterday` Date Range ([`76278b57`](https://github.com/explodingcamera/liwan/commit/76278b579c5fe1557bf1c184542ed6ed2aba57cd))
- Fixed issue with NaN values in the bounce rate metric ([eb1415d](https://github.com/explodingcamera/liwan/commit/eb1415d6bdf6d3be9509b0b4fa743b6f112b2c0a))

### Other

- Removed Sessions and Average Views per Session metrics. They were not accurate and were removed to avoid confusion.
- Added more tests & improved API performance ([`95d95d0`](https://github.com/explodingcamera/liwan/commit/95d95d0f4670d20a6fa4fc6a7f4b17e4b1854391))

## [v0.1.1] - 2024-09-24

### ⚡ Performance

- **Database indexes**: Removed unnecessary indexes to improve performance and reduce disk usage ([`6191a72`](https://github.com/explodingcamera/liwan/commit/6191a72f08e8659237bc6c22139bde94432f66bb))

## [v0.1.0] - 2024-09-18

This is the first full release of the Liwan! 🎉
All essential features for web analytics are now available, including:

- Live tracking of page views
- Geolocation of visitors
- Automatic GeoIP database updates
- Basic user management
- Filtering and searching
- Multiple tracking dimensions: URL, referrer, browser, OS, device type, country, and city
- Multiple metrics: page views, unique visitors, sessions, and average views per session
- Multiple date ranges (custom date ranges are coming soon!)
- Documentation and a simple setup guide at [liwan.dev](https://liwan.dev)
- A simple and clean UI
