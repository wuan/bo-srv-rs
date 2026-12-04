# demo Specification

## Purpose
Fixture for spec-model and spec-link tests.

## Requirements

### Requirement: Things merge

The system SHALL merge overlapping things.

#### Scenario: Two things become one

- **WHEN** two things overlap
- **THEN** one thing is produced

### Requirement: Legacy behaviour

The system SHALL keep the legacy behaviour.

#### Scenario: Legacy still works

- **WHEN** a legacy request arrives
- **THEN** it is answered
