# Design

## How sure is "90 %"

See `add-sheet-by-surroundings`: since then the sheet is found by what is around it. The search by outlines that was here took one panel of a folded sheet for a
whole one.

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
