Without a template, stored files are named by number. With one, the folder with your documents makes sense without whitepaper as well.

Set it under **Settings → Server → File names**, which shows what your newest document would be called, or with `PAPERLESS_FILENAME_FORMAT`:

| Template | Result |
|---|---|
| `{{ created_year }}/{{ correspondent }}/{{ title }}` | `2026/City_Power/Annual_statement.pdf` |
| `{{ document_type }}/{{ created }} {{ title }}` | `Bill/2026-03-04 Annual_statement.pdf` |

Documents that are here already are renamed when they are changed next.

## Variables

| | |
|---|---|
| **Date of the document** | `created` `created_year` `created_year_short` `created_month` `created_month_name` `created_month_name_short` `created_day` |
| **Day it was added** | `added` `added_year` `added_year_short` `added_month` `added_month_name` `added_month_name_short` `added_day` |
| **Labels** | `title` `correspondent` `document_type` `tag_list` `asn` |
| **Other** | `owner_username` `original_name` `doc_pk` |

A part can depend on whether there is a value:

```
{{ created_year }}/{% if correspondent %}{{ correspondent }}{% else %}nobody{% endif %}/{{ title }}
```

There are no filters (`|upper`), loops, or conditions inside conditions. A template that is not understood is refused with the reason.

## Storage paths

A **storage path** (*Manage → Storage paths*) is a template for some documents only, and goes before the general one. It can be given by a
[rule](Labels-and-Automatic-Filing#rules), e.g. to put everything about taxes into one folder.

> [!WARNING]
> Do not rename, move or change files in the `media` volume yourself. whitepaper would no longer find them. Reading them is fine.
