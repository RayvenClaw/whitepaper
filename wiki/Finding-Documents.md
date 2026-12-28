## Anything, from anywhere: Ctrl+K

<kbd>Ctrl</kbd> <kbd>K</kbd> (<kbd>⌘</kbd> <kbd>K</kbd> on a Mac) finds documents, labels, saved views and pages. A few letters are enough.

## Searching

| You type | It finds |
|---|---|
| `power bill` | documents with both words, anywhere in title, text, labels, notes or custom fields |
| `Rechnung` | also "Rechnungen" and "Rechnungsnummer". The exact word counts for more. |
| `"annual statement"` | exactly these words, next to each other |
| `insurance OR policy` | documents with one or the other |
| `insurance NOT car` | leaves out those with "car" |
| `NOT car` | everything without "car" |
| `inv*` | everything that begins with "inv" |
| `title:tax` | "tax" in the title |

`AND`, `OR` and `NOT` are written in capitals. Brackets have no effect.

These fields can stand before a word or a phrase:
`title:` `content:` `correspondent:` `type:` `tag:` `note:` `custom_fields:`

Accents make no difference, "Strasse" finds "Straße", and a word that was split at the end of a line is found as a whole.
Two-letter words and numbers are taken as they are: add `*` to find longer ones.

## Filters

Beside the search field are tag, correspondent, type and storage path, each also with "without". More filters are for the date, tags a document must *not* have, a custom
field, and the inbox. All that are in effect stand above the list, and a click takes one away.

A custom field can be compared, too: an amount above 100, a date before today, or just that the field is there.

## Saved views

**Save view** keeps filters and order under a name. A view can stand in the menu and on the dashboard, and can be [shared](Users-and-Permissions). To change one, set
the filters as you want them, choose *Save view* and pick the view to replace.

Views are stored the way paperless-ngx does it, so other apps show them as well.

## Similar documents

On a document's page, open *Similar documents*.

## Many at once

Select documents with their boxes. Everything a filter finds can be selected, not only one page. Then add or remove tags, set
correspondent, type, storage path or a custom field, merge, [clean up scans](Working-on-Pages#clean-up-a-scan), change permissions, download a ZIP, or move them to the trash.
Such a change is made completely or not at all.
