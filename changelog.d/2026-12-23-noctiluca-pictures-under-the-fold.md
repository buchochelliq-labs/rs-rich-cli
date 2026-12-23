### Noctiluca: pictures under Chrome's fold load, and are the right pixels (0.1.2)

Seen on a live video site's results: a shelf's thumbnails were grey
boxes, or the wrong part of the page, and stayed so. Five causes, each
with its rule; fixture `lazy-shelf.html`, tests over the scripted engine
(which now models a script's lazy loading, and captures that are
textured) and against a live Chrome.

- **A picture the view shows is fetched even when Chrome has not come
  near it.** A screen of the projection holds more of the page than
  Chrome's viewport, and a page that gives a picture its source only
  near that viewport (an IntersectionObserver's lazy loading) left the
  pictures under Chrome's fold with none. The app tells the tab which
  pictures on screen, or on the screen under it, have no pixels
  (`Command::Pictures`); the tab asks the element itself, and shows
  Chrome the place of the first that is waiting (`Engine::peek`: scroll
  there, two animation frames, scroll back, in one call), with the
  others that fit in the same viewport. The page loads them and they are
  captured as any picture. The reading position does not move, in the
  view or in Chrome, and the app hears of no scroll. Bounded: one peek a
  turn, a third of a second apart, only once the view and Chrome's own
  scroll are at rest; a picture's place is shown twice at most, so one
  whose load fails ends as its alt text and one the page never gives a
  source as its box, as before; at most eight pictures are asked about
  for a peek. Nothing is sent with pictures off, and no place is shown
  while a video is cast or in the pixel view, whose frames are of
  Chrome's viewport. A browser-deferred `loading=lazy` picture on screen
  is also asked for however far it is from Chrome's view.
- **Chrome's pixels of a picture are taken inside its viewport.** A
  capture of what the viewport does not hold has Chrome lay the page out
  for a larger window for a moment. A page that follows its window then
  drew its shelf with other columns: a thumbnail's place held parts of
  two cards and the white of the page; and it built the shelf's elements
  anew, so the pictures just captured were new pictures, captured in
  turn, without end (a reading and a capture every two seconds, the
  shelf grey all the while; 450 nodes added after each such capture on
  the live page, none after one inside the viewport). The page is now
  scrolled to the boxes for the capture and put back
  (`Engine::capture_shown`), which changes no size; boxes are grouped so
  each capture fits in the viewport with room for the bars at its edges.
  A capture that scrolls waits, like a peek, until Chrome's own scroll
  has been at rest for a third of a second: a wheel turn is animated,
  and the page would be put back where the turn had got to.
  Where the page cannot be scrolled (a video cast, the pixel view, a
  picture taller than the viewport, a fixed layer over the place),
  captures outside the viewport come one at a time, 150 ms apart, so the
  page can say it changed.
- **A picture whose element the page replaces with a twin keeps its
  pixels.** An `<img>` that is gone hands its still, and what was tried
  for it, to a new one with the same source at the same size: a list
  rendered again costs no new read or capture. One whose file was at
  the decoder at that moment is read again at once.
- **A blank capture of a loaded picture is taken again.** Chrome decodes
  a picture it has only just loaded when it first paints it: one flat
  colour was read as a load that ended empty, and the picture's box was
  dropped for good. A flat capture of an `<img>` that has its picture is
  taken again once, 0.6 s later; flat twice, it shows nothing, as
  before.
- **A still whose box moved is taken again.** Pixels cut by a reading's
  boxes while the page was moving can be of the layout before or after:
  a still whose box is somewhere else by the next reading is taken
  again where the box is, twice at most; the picture shown stays until
  the new one is decoded.

Cost, measured on the live page (debug build, a shared 4-core machine):
a peek 75 to 90 ms, a scrolled capture about the same; both happen only
for pictures on screen that need them, and the capture loop that ran
for ever before ends after its first turns.
