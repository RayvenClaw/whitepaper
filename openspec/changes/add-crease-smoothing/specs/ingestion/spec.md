# Spec Delta

## ADDED Requirements

### Requirement: Creases are smoothed out on request
For pages that are cleaned up, `POST /api/documents/{id}/looks/` and the `bulk_edit` method `clean_up` SHALL accept `smooth`. If it is true, the bent edges
and lines of the sheet SHALL become straight and the light and shadow of its folds SHALL go before the look is applied and the text is recognised.
The look `original` SHALL refuse it. Without it, pages SHALL be cleaned up as before.

#### Scenario: Letter folded in three
- **WHEN** a photo of a letter with a dark panel between two folds is cleaned up with `smooth`
- **THEN** the paper is white and the writing dark on all three panels

#### Scenario: Crumpled page
- **WHEN** a photo of a crumpled page with bent lines is cut to the paper and cleaned up with `smooth`
- **THEN** its lines and edges are straight, nothing of the table is left, and its proportions are those of the sheet

#### Scenario: As it was sent
- **WHEN** `smooth` is asked for with the look `original`
- **THEN** the request is refused and says why

### Requirement: Smoothing makes nothing up
Smoothing SHALL only move places and make them brighter or darker; it SHALL NOT add, remove or redraw writing. Pictures, stamps and coloured boxes SHALL stay, a
page that is flat already SHALL NOT be moved, and the original file SHALL be kept.

#### Scenario: Flat page with print
- **WHEN** a flat scan with a coloured box and a picture is cleaned up with `smooth`
- **THEN** both are where they were, with their colours

### Requirement: Smoothed pages are remembered
`smooth` SHALL be stored for each page, follow its page when pages are deleted, be independent of the cut, and be part of `export` and `import`.

#### Scenario: Older export
- **WHEN** an export without `smooth` is imported
- **THEN** its cleaned up pages keep their creases
