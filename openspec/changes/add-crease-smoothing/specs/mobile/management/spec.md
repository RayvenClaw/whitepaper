# Spec Delta

## ADDED Requirements

### Requirement: Smoothing out creases from the app
The app SHALL offer to smooth out creases wherever it offers to clean up documents on the server: for one page or all, with a preview, and for several documents.

#### Scenario: One page
- **WHEN** "Smooth out creases and folds" is switched on for a page and the look grey is applied
- **THEN** the preview showed it that way, and the server is asked for grey without creases for that page
