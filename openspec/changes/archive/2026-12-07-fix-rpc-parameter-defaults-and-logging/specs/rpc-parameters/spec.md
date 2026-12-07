## ADDED Requirements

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

## MODIFIED Requirements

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
