# Design

## How sure is "90 %"

For a four-sided shape in the picture: the share of each side, from corner to corner, that lies on an edge or is lighter inside
than outside, the mean of all sides and the weakest one counting half each; times how well the shape is filled; times 0.7 to 1 by how much of the
outline has lighter paper inside. The last factor keeps tables and frames printed on a page apart from a page: these have
the same paper on both sides. "Lighter" compares the lightest spots nearby, so that a line or writing beside the edge does not count.

Closed outlines are looked at first, the largest and clearest in front. Writing that runs into the edge or a curled corner leaves none; then each
side is looked for by itself, as the server does for uploaded photos.

Measured with 47 pictures (photos of letters, receipts, books and handwriting on wood, cloth and in shadow, and pages that fill the
picture): the 27 sheets that are wholly in the picture were all found and got 0.89 or more, what is printed on pages 0.7 or less. The one
exception is a white panel on a coloured flyer that fills the picture.

Below 0.75 a photo is left whole. Before, a page added from pictures could be cut to a table on it.

## When the photo is taken

- 0.9 on average over the last 0.7 seconds and at least four pictures, no corner having moved by more than 1.5 % of the picture.
- The whole page is in the picture and takes up at least a fifth of it.
- The camera has focused; if it does not within a second, the photo is taken all the same.

## The same page twice

A page is remembered as 48 × 64 points without light and shadow. The same page gives a correlation of 0.75 or more, also from
elsewhere, two pages of text below 0.5 as a rule. The limit is 0.72 after the page was out of sight, and 0.5 while it was not. Two copies
of a form or two empty pages look the same: then the scanner says so, and a tap takes the photo.

## Files

The photos are written as `capture-….jpg`, `capture-….2.jpg`, …, under their name only once complete, with the corners seen live beside
them. The scan takes over what is there, one after the other, also after Android ended the app. The corners are looked for again in the photo,
which is sharper; the ones seen live count if nothing is found, or something else.
