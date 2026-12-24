# Design

Two steps, before the look is applied: the sheet is made flat, then the light on it even.

## The shape

What was straight before the sheet was bent has to become straight again:

- **The edges of the paper**, where a page was cut out of a photo: near each side of the cut the best way along the step from paper to something
  else is looked for. It starts and ends near the corners, which somebody has set or accepted.
- **Lines of writing**: letters beside each other. Most stand on the line; those that reach below it count little.
- **Printed lines**, level and upright.

One smooth field for the whole sheet moves all of these to where they belong: the least bent one that does, found by least squares on a grid of knots
4 mm apart, coarse first. What does not fit counts less and less. Then it is done once more with the lines found in the flattened picture: on a steep facet,
letters of one line are not seen as such. The photo is sampled once, from where each place really is.

Three things keep it honest:

- Each line is held softly where it is. Otherwise all lines would be straightest on top of each other: one test page came out at 40 % of its height,
  with perfectly straight lines.
- If the sheet would fold over itself, it is made stiffer until it does not.
- A page that is flat already (nothing would move by 0.2 mm) is not sampled again and stays as it is.

A page on its side is recognised by its lines being upright. A page that lies askew is turned, not slanted.

## The light

For each place the colour of the paper there is needed, also under the writing, with the steps at folds staying sharp:

- The brightest nearby is paper. "Nearby" is wide where something is written (between letters there is no paper to be seen, only between lines) and narrow
  elsewhere, to follow the folds. A valley of a fold is broader than a stroke, paler than the ink of this page, and longer than a letter out of focus.
- What is left are areas of one brightness. The largest is paper. The next ones are too if they are lit differently, and not if they are printed:

| | paper in other light | printed |
|---|---|---|
| step at the edge | uneven along the edge (spread ≥ 0.75 of the step) | the same all around (≤ 0.26) |
| colour | changes little, more if much darker | changes |
| inside | dark writing on it, or nothing | edges everywhere (pictures) |

  An evenly darker panel from edge to edge without another colour is a sheet folded in three, not print.
- The map of the light is coarser than the photo. Right at a fold, what is neither darker nor brighter than the paper on both sides is paper; otherwise
  a thin line would stay at each fold.
- Printed areas say nothing about the light; it is filled in from around them. So pictures, stamps, coloured boxes and pale watermarks stay.
- Light print on black has no paper to go by: such a page keeps its light.

## Measured

With the DocUNet benchmark: 65 pages, each folded or crumpled and photographed twice, with a clean scan of each to compare with; and with
16 photos in full size of bent pages, books and receipts.

| | cleaned up as before | with creases smoothed out |
|---|---|---|
| words recognised, 9 bent pages in full size (3 481 in the clean scans) | 2 178 | 3 034 |
| words recognised, 104 pages already unbent, shadows of the folds only (46 304) | 40 077 | 40 577 |
| the same pages at 1 000 pixels, as a messenger sends them; the light only | 31 025 | 32 649 |
| lines off level, median of 123 bent pages, 1 800 pixels high | 2.3 px | 0.6 px |

Time for a page of 8 megapixels: 2.3 seconds, on six cores that were busy with five others.

## Limits

- Lines on steep facets in small photos may stay a little bent.
- Sideways, only the edges of the paper and upright printed lines are known. Letters on a slanted facet may keep a slight lean.
- Pages that are pictures from edge to edge have little to go by, only their edges.
- A pale grey box may be taken for shade and become white, as before.
