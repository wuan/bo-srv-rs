## MODIFIED Requirements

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
