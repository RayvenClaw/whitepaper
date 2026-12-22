# Spec Delta

## ADDED Requirements

### Requirement: Android package on version tags
Pushing a `v*` tag SHALL lint and test the app, build a signed, installable APK whose version is taken from the tag, and attach it with its SHA-256 sum to the release of that tag. A missing signing key SHALL fail the build before compiling, with a message naming what to set. A failure SHALL NOT keep the server image from being published.

#### Scenario: Release
- **WHEN** `v1.2.0` is pushed
- **THEN** the release `v1.2.0` has `whitepaper-v1.2.0.apk`, which installs over the version before it
