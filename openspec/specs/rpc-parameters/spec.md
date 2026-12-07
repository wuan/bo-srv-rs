# rpc-parameters Specification

## Purpose

The JSON-RPC data methods take their parameters positionally or by name.
The deployed clients (the Android app in particular) send positional arrays,
so each method's parameter order and defaults are part of the wire format,
together with the faults for missing or ill-typed parameters and the way
arguments are coerced, clamped and validated.

## Requirements

### Requirement: Parameters are passed by position or by name

The system SHALL accept a data method's `params` as a JSON array, mapped to
the method's parameters in their declared order, or as a JSON object, mapped
by parameter name. Omitted or `null` `params` SHALL count as no parameters.
Positional values beyond the method's parameter list SHALL be ignored. A
`params` value that is neither an array, an object nor `null` SHALL be
rejected with the fault code `-32602`.

#### Scenario: Positional parameters follow the declared order

- **WHEN** a `get_strikes_grid` request sends `params` `[30, 10000, 0, 1, 0]`
- **THEN** the first value is used as `minute_length`, so the result covers 30 minutes (`dt` 1800)

#### Scenario: Named parameters are mapped by name

- **WHEN** a `get_strikes_grid` request sends `params` `{"minute_length": 10, "region": 1}`
- **THEN** the request is served with `minute_length` 10 (`dt` 600)

#### Scenario: Extra positional values are ignored

- **WHEN** a `get_strikes_grid` request sends more positional values than the method has parameters
- **THEN** the extra values are ignored and the request is served as if they were absent

#### Scenario: Params of the wrong type are invalid

- **WHEN** a request's `params` is a number, string or boolean
- **THEN** the response is a fault with code `-32602`

### Requirement: Missing required parameters are a fault

The system SHALL answer a request that omits a required parameter with the
fault code `8002` and the message
`missing 1 required positional argument: '<name>'`, naming the first missing
parameter in declared order. A required parameter that is present, even as
`null`, SHALL NOT produce this fault.

#### Scenario: A missing positional required parameter is named

- **WHEN** a `get_strikes_grid` request has no `params`
- **THEN** the response is a fault with code `8002` and the message names `minute_length`

#### Scenario: A missing named required parameter is named

- **WHEN** a `get_strikes_grid` request sends `params` `{"region": 1}`
- **THEN** the response is a fault with code `8002` and the message names `minute_length`

#### Scenario: The first missing required parameter is reported

- **WHEN** a `get_local_clusters` request sends neither `x` nor `y`
- **THEN** the fault message names `x`

### Requirement: Strike and grid methods have fixed parameters

These methods SHALL take these parameters in this order (`*` required,
defaults in brackets); the order is part of the wire format. The legacy
names `get_strikes_raster` and `get_strokes_raster` SHALL take the
parameters of `get_strikes_grid`.

| Method | Parameters |
| --- | --- |
| `get_strikes` | `minute_length`*, `id_or_offset` (0) |
| `get_strikes_grid` | `minute_length`*, `grid_base_length` (10000), `minute_offset` (0), `region` (1), `count_threshold` (0) |

#### Scenario: Strike and grid methods keep their parameter order and defaults

- **WHEN** the parameters of `get_strikes`, `get_strikes_grid` and its legacy names are resolved
- **THEN** they match the table in order, required flags and defaults

### Requirement: Global and local grid methods have fixed parameters

These methods SHALL take these parameters in this order (`*` required,
defaults in brackets); the order is part of the wire format.

| Method | Parameters |
| --- | --- |
| `get_global_strikes_grid` | `minute_length`*, `grid_base_length` (25000), `minute_offset` (0), `count_threshold` (0) |
| `get_local_strikes_grid` | `x`*, `y`*, `grid_base_length` (10000), `minute_length` (60), `minute_offset` (0), `count_threshold` (0), `data_area` (5) |

#### Scenario: Global and local grid methods keep their parameter order and defaults

- **WHEN** the parameters of `get_global_strikes_grid` and `get_local_strikes_grid` are resolved
- **THEN** they match the table in order, required flags and defaults

#### Scenario: Omitting the global grid base length serves the global grid

- **WHEN** an allowed client sends `get_global_strikes_grid` with only `minute_length`
- **THEN** the global grid is returned for `grid_base_length` 25000

### Requirement: Cluster methods have fixed parameters

The cluster methods SHALL take these parameters in this order (`*` required,
defaults in brackets); the order is part of the wire format.

| Method | Parameters |
| --- | --- |
| `get_global_clusters` | `minute_length`*, `minute_offset` (0), `interval_count` (1) |
| `get_local_clusters` | `x`*, `y`*, `minute_length` (60), `minute_offset` (0), `data_area` (5), `interval_count` (1) |

#### Scenario: Cluster methods keep their parameter order and defaults

- **WHEN** the parameters of `get_global_clusters` and `get_local_clusters` are resolved
- **THEN** they match the table in order, required flags and defaults

### Requirement: Arguments are coerced to integers

The system SHALL convert each argument of a data method to an integer:
integer numbers as they are, other numbers truncated toward zero, strings
that parse as an integer after trimming whitespace, and booleans as 1 and 0.
Any other value (a non-integer string, `null` for a required parameter, an
array or an object) SHALL make the data method return the empty object `{}`,
not a fault, and SHALL log the request as blocked with a reason naming the
first argument that could not be converted.

#### Scenario: Numbers, integer strings and booleans are converted

- **WHEN** an argument is `1.7`, `-1.7`, `" 12 "`, `true` or `false`
- **THEN** it is used as `1`, `-1`, `12`, `1` or `0`

#### Scenario: A non-integer argument yields an empty result

- **WHEN** a `get_strikes_grid` or `get_global_clusters` request from an allowed client sends `minute_length` `"x"`
- **THEN** the result is `{}` and the request is logged as blocked with the reason `minute_length is not an integer: "x"`

### Requirement: The time window is clamped

The system SHALL clamp `minute_length` to 0..1440 minutes and SHALL use 60
when the clamped value is 0. It SHALL then clamp `minute_offset` to
`-(1440 - minute_length)`..0, so the window always lies within the last 24
hours. Out-of-range values SHALL NOT be rejected.

#### Scenario: Out-of-range windows are clamped

- **WHEN** a request asks for `minute_length` 0, or 2000 with `minute_offset` 500, or 30 with `minute_offset` -10000
- **THEN** the window used is 60 minutes, 1440 minutes ending now, or 30 minutes with offset -1410

### Requirement: The grid base length is validated per endpoint

The system SHALL accept a `grid_base_length` only if it is one of 5000,
10000, 25000, 50000 and 100000 and at least the endpoint's minimum: 25000
for `get_global_strikes_grid`, 5000 for the other grid methods. Any other
value SHALL block the request: the result is the empty object `{}` and the
request is logged as blocked.

#### Scenario: Values below the minimum or outside the set are blocked

- **WHEN** a grid request sends `grid_base_length` 1000 (below 5000) or 20000 (not in the set)
- **THEN** the request is blocked

#### Scenario: The global grid requires at least 25000

- **WHEN** an allowed client sends `get_global_strikes_grid` with `grid_base_length` 10000
- **THEN** the result is `{}`

#### Scenario: The global grid serves 25000

- **WHEN** an allowed client sends `get_global_strikes_grid` with `grid_base_length` 25000
- **THEN** the grid is returned

### Requirement: Local areas have a minimum size

The system SHALL use a `data_area` of at least 5 for the local endpoints;
smaller values SHALL be raised to 5.

#### Scenario: A smaller data area is raised to 5

- **WHEN** a `get_local_clusters` request sends `data_area` 1
- **THEN** the request is served for a data area of 5

### Requirement: An explicit null for an optional parameter gets its default

The system SHALL treat an optional parameter that is present as `null`, by
position or by name, like an omitted one and use its default. A required
parameter that is present as `null` SHALL be passed on unchanged, so it fails
the integer coercion.

#### Scenario: Null optional parameters get their defaults

- **WHEN** a `get_strikes_grid` request from an allowed client sends `params` `[10, null, null, null, null]` or `{"minute_length": 10, "region": null}`
- **THEN** the request is served as if the null parameters were omitted (`dt` 600)

#### Scenario: A null required parameter is blocked

- **WHEN** a `get_strikes_grid` request sends `minute_length` `null`
- **THEN** the result is `{}` and the request is logged as blocked, naming `minute_length`
