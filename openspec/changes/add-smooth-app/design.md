# Design

## Reading and writing beside the screen

`ctl/library.rs` owns what the screen knows of the library. Two threads with a connection each: one reads, one writes. SQLite lets readers go on while somebody writes, so a sync holds up
the writing thread at most. Settings are kept in memory as well: they count at once and are written behind, in their order.

After each change and each sync the app asks for a new look at the library. It is taken once, however many ask, and only if the library has changed (`PRAGMA data_version` and the
number of rows changed by this connection). What comes back is compared with what is shown, and only rows that differ are drawn anew. The only reading done on the screen's thread is the
first one, when the app starts and there is nothing to show yet.

*Alternative:* one connection behind a lock: that is what there was, in effect.

## An index with everything lists need

In the table of documents their text comes before most columns, so that every look at them went past all of the text. `docs_list` holds what lists, counts and orders need, and
storage path, number of pages and custom fields became generated columns, so that it can hold those, too. Names are sorted by a key worked out once (`names.rs`, for the server as well),
not by comparing them letter by letter again and again.

## Watching a finger instead of taking it

Slint's `SwipeGestureHandler` holds back every press for 100 ms and tells nobody what happens meanwhile. Around a list this means that it begins to move late, and that a flick shorter than
that is lost or, if it stays within one row, a tap on it. The gesture for pulling the page down was built that way.

A `TouchArea` around the same list gets the finger's place with every movement, also while the list has the finger, and holds nothing back (`Watch` in `widgets.slint`). All
gestures are made with it: it tells what a finger does, and the list is told not to scroll once it is clear that a document is being pushed to the side. It is clear after 8 pixels, if they go
at least one and a half times as far to the side as down and the list has not begun to scroll.

A jump of more than 120 pixels from one event to the next is another finger, and the gesture begins anew. A mouse or a pen in the air looks the same from outside; the row it
points at is told the difference and passes it on (`Tap`).

For the same reason lists are no longer the `ListView` of the widget style but one of our own of the same name, which Slint fills in the same way: only rows on the screen exist.

## Motion

`Way` goes from 0 to 1 and back; whatever comes and goes hangs on one. It counts pictures rather than time: the first picture of something new takes longest, and an animation by the
clock would have jumped over most of its way by then. So no picture counts for more than a thirtieth of a second. On a phone that keeps up it is the same as going by the clock.

Pages: the new one comes in from the side it lies on and gets visible quickly; the old one is gone at once. *Alternative:* moving both: all pages share the same data, so the
old one would change its content while it leaves, and two pages at a time cost twice as much to draw just when time is short.

Pages one comes back to stay in the window, invisible: the four main ones from their first visit on, the settings and a document while a page of theirs is open.

"Remove animations" is respected by Slint itself: an animated value has arrived at once then. `Way` tries that with a value nobody sees, and does the same.

## Looking closely

Before, whole pages were drawn anew as large as they were enlarged, at most 24 million pixels each: about 100 MB for a page, still not sharp from four times on, and a second or more to draw on a phone. Now
pages are drawn as wide as the screen, and on top of them the part that is on the screen, with a margin of 15 % on each side, in the screen's own resolution. That costs a
screenful and a half whatever the enlargement is. While one moves on, the last part stays until the next is there.

## Frames

Some phones show an app like this one 60 pictures a second though the screen can do 120. The activity asks for the highest rate at the resolution in use (`preferredDisplayModeId`). The
phone can still go lower to save power.

## Tests

The tests drive the real screens with touch events. `tests/touch.rs` has every gesture and what it must not be taken for, `tests/smooth.rs` a sync that writes while things are tapped; both fail
with the old code. Time in the tests can be moved on, so waiting for what moves takes no time, and pictures of any moment of a movement can be taken (`film` in `tests/smooth.rs`).
While a finger moves, time passes only as the test says, so a flick is as quick on a busy machine as on an idle one.

Everything beside the screen answers when it likes. With `LATE=300` each answer takes 300 ms longer: whatever does not wait for it, in the tests or in the app, shows. That is how
two old faults were found: "Edit" right after opening a document offered the one opened before it, and a page that was saved slowly closed the one the user had gone to.

`SLOW=40` lets each picture take up to 40 ms longer, one more than the other: what depends on when they come shows here and not first on a slower machine. Slint takes numbers for equal that are
less than a millionth apart, so what moves is at its end a moment before it is; where it ends is therefore set, not worked out.

## Measured

On the build machine with an optimised build (`measure` in `tests/smooth.rs`): 10,000 documents, 200 correspondents, 60 tags.

| | before | now |
|---|---|---|
| start, with the first pictures | 2,330 ms | 82 ms |
| a tap on a label until its documents show | 2,660 ms | 12 ms |
| a search | 3,421 ms | 91 ms, 80 of them to wait for more letters |
| longest time the screen's thread was busy with one thing, drawing aside | 198 ms | 2 ms |
| the same while a sync writes | 2,049 ms | 2 ms |

A phone is slower than that, by a factor of three to five.

In the emulator with Android 14, which has neither a graphics chip nor a processor that helps it and needs 50 ms for a picture, a page opened for the first time is seen coming in ten pictures. With
animations by the clock there were three, as the first one took half a second.

## Limits

- Not tried on a real phone.
- A row pushed aside in the inbox comes back after three seconds if the change could not be written.
- Chips that scroll sideways inside a page that scrolls down (the dates in the filter) still lose flicks shorter than 100 ms.
