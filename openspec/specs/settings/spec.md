# settings Specification

## Purpose

The service and the CLI tools resolve every setting from a command-line
option, an environment variable, the INI config file or a built-in default,
in that order, so operators can configure them per deployment without
changing code, and a missing config file never prevents startup.

## Requirements

### Requirement: Settings resolve as CLI over environment over config file over default

The system SHALL resolve each setting from the first source that sets it, in
this order: a command-line option (where the tool has one), an environment
variable, the INI config file, the built-in default. `bo-webservice` SHALL
offer the options `--port`/`-p`, `--protocol`, `--servicelog` and
`--geoip-db`; an invalid `--protocol` value SHALL be rejected.

#### Scenario: A command-line option overrides the configuration

- **WHEN** `bo-webservice` is started with `--port 9999` while the configuration says 8080
- **THEN** the service uses port 9999, and without the option it uses the configured port

#### Scenario: A command-line protocol overrides the configuration and is validated

- **WHEN** `--protocol lsp` or `--protocol http` is given against a different configured protocol, or `--protocol bogus`
- **THEN** the option's protocol is used, and `bogus` is rejected

#### Scenario: The GeoIP database follows the precedence

- **WHEN** neither option nor configuration sets the GeoIP database, then the configuration sets one, then `--geoip-db` sets another
- **THEN** the built-in default path, the configured path and the option's path are used in turn

### Requirement: Settings can be set by environment variables

The system SHALL read `BO_SERVICE_PORT`, `BO_SERVICE_PROTOCOL`,
`BO_SERVICE_SERVICELOG` (legacy `BO_SERVICE_LOG_DIR`), `BO_GEOIP_DB`
(legacy `BO_SERVICE_GEOIP_DB`), `BO_DB_HOST`, `BO_DB_PORT`, `BO_DB_NAME`,
`BO_DB_USER`, `BO_DB_PASSWORD`, `BO_DB_CONNECTION_COUNT`,
`BO_BLITZORTUNG_USERNAME`, `BO_BLITZORTUNG_PASSWORD`, `BO_STATSD_HOST`,
`BO_STATSD_PORT` and `BO_STATSD_PREFIX`.

#### Scenario: Environment variables override the config file

- **WHEN** the config file sets the database host, connection count, protocol, StatsD and credential values and the corresponding `BO_*` variables are set too
- **THEN** the environment values are used and values the environment does not set keep their file value

#### Scenario: Legacy environment variable names are accepted

- **WHEN** only `BO_SERVICE_LOG_DIR` or `BO_SERVICE_GEOIP_DB` is set
- **THEN** it is used like `BO_SERVICE_SERVICELOG` or `BO_GEOIP_DB`

### Requirement: The config file is found by BO_CONFIG or a fixed search

The system SHALL read the INI file named by `BO_CONFIG` when that variable
is set and not empty. Otherwise it SHALL search `./blitzortung.conf`, then
`/etc/blitzortung.conf`, and read the first that can be read. A file in the
search that exists but cannot be read SHALL be named in a warning, and the
search SHALL go on to the next location. The legacy YAML `config.yml` SHALL
NOT be read.

#### Scenario: BO_CONFIG names the file

- **WHEN** `BO_CONFIG` points at an INI file
- **THEN** its values are used and it is reported as the loaded file

#### Scenario: The current directory is searched first

- **WHEN** `BO_CONFIG` is not set and `./blitzortung.conf` exists
- **THEN** that file is used

#### Scenario: The search covers the current directory and /etc

- **WHEN** no config file is found
- **THEN** the searched locations are reported as `./blitzortung.conf` and `/etc/blitzortung.conf`, in that order

#### Scenario: An unreadable config file in the search is skipped with a warning

- **WHEN** `BO_CONFIG` is not set, `./blitzortung.conf` exists but cannot be read, and `/etc/blitzortung.conf` can be read
- **THEN** a warning names `./blitzortung.conf` and the reason, and `/etc/blitzortung.conf` is used

### Requirement: A missing config file falls back to the defaults with a warning

The system SHALL NOT fail when no config file is found or the file named by
`BO_CONFIG` cannot be read. It SHALL warn, naming the searched locations and
stating that `config.yml` is not read, and SHALL continue with the built-in
defaults (environment variables still apply).

#### Scenario: No config file found

- **WHEN** no config file exists in the searched locations
- **THEN** the built-in defaults are used and the warning names the searched locations and says `config.yml` is not read

#### Scenario: An explicit config file is missing

- **WHEN** `BO_CONFIG` names a file that does not exist
- **THEN** the file is reported as explicitly requested but missing, and the built-in defaults are used

### Requirement: Settings have fixed defaults

Without any source, the system SHALL use: port 8080, protocol `http`;
database host `localhost`, port 5432, name `blitzortung`, user
`blitzortung`, empty password, 3 connections; StatsD at `localhost:8125`
with prefix `org.blitzortung`; usage logging disabled; GeoIP database
`/var/lib/GeoIP/GeoLite2-City.mmdb`.

#### Scenario: Service defaults

- **WHEN** nothing sets the port, protocol or StatsD receiver
- **THEN** the service uses port 8080, protocol `http` and StatsD at `localhost:8125` with prefix `org.blitzortung`, so its metrics start with `org.blitzortung.service`

#### Scenario: Database defaults

- **WHEN** nothing sets the database settings
- **THEN** host `localhost`, port 5432, database `blitzortung` and 3 connections are used

### Requirement: Usage logging needs a configured, writable directory

The system SHALL enable the usage log only when a servicelog directory is
configured (option, environment or config file) and that directory exists
and is writable; there SHALL be no implicit default directory. A configured
directory that is missing, is not a directory, or is not writable SHALL
leave usage logging off while the service runs on, and SHALL be reported
with the reason: `does not exist`, `is not a directory` or `is not writable
by the service user`.

#### Scenario: No configured directory disables usage logging

- **WHEN** no servicelog directory is configured, even if `/var/log/blitzortung` exists
- **THEN** usage logging is disabled

#### Scenario: A configured writable directory enables usage logging

- **WHEN** the configured or `--servicelog` directory exists and is writable
- **THEN** usage logging writes there, with `--servicelog` taking precedence over the configuration

#### Scenario: A configured directory that cannot be used leaves logging off

- **WHEN** the configured or `--servicelog` directory is missing, or is a regular file
- **THEN** it is reported as unusable, as `does not exist` or `is not a directory`, and usage logging stays off

### Requirement: An empty servicelog variable disables usage logging

An empty `BO_SERVICE_SERVICELOG` SHALL disable usage logging, even when the
config file sets a directory.

#### Scenario: An empty environment value disables usage logging

- **WHEN** `BO_SERVICE_SERVICELOG` is set to an empty value while the config file sets a directory
- **THEN** usage logging is disabled

### Requirement: A file path given to --servicelog uses its directory

A `--servicelog` value that names a file with an extension SHALL use the
directory containing it.

#### Scenario: A file-like --servicelog path uses its directory

- **WHEN** `--servicelog /var/log/blitzortung/servicelog.log` is given
- **THEN** `/var/log/blitzortung` is used as the directory

### Requirement: The statistics tool finds the log directory

`bo-servicelog-stats` SHALL read its log directory from `--dir`, else from
the configured servicelog directory, else `/var/log/blitzortung`.

#### Scenario: The log directory follows --dir, configuration, default

- **WHEN** `--dir` is given, or only a servicelog directory is configured, or neither
- **THEN** the tool reads `--dir`, the configured directory, or `/var/log/blitzortung`

### Requirement: Importers report metrics under their own prefix

Each tool SHALL append its own name to the configured StatsD prefix: the
service SHALL send its metrics under `<prefix>.service`, and the importers
and `bo-cluster --metrics` under `<prefix>.import`. An empty prefix SHALL
leave only the tool name.

#### Scenario: Importers default to the import prefix

- **WHEN** an importer reports a metric with no prefix configured
- **THEN** the metric name starts with `org.blitzortung.import`

#### Scenario: A configured prefix is used by importers

- **WHEN** the configured StatsD prefix is `my.prefix`
- **THEN** importer metrics start with `my.prefix.import`

#### Scenario: The service and the importers append their names to the prefix

- **WHEN** the configured StatsD prefix is `my.prefix`
- **THEN** service metrics start with `my.prefix.service` and importer metrics with `my.prefix.import`

#### Scenario: An empty prefix leaves only the tool name

- **WHEN** the configured StatsD prefix is empty
- **THEN** service metrics start with `service` and importer metrics with `import`
