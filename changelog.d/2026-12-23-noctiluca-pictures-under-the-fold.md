### Noctiluca: pictures under Chrome's fold load (0.1.2)

- **A picture the view shows is fetched even when Chrome has not come
  near it.** A screen of the projection holds more of the page than
  Chrome's viewport, and a page that gives a picture its source only
  near that viewport (an IntersectionObserver's lazy loading: a video
  site's results, a shelf further down) left the pictures under
  Chrome's fold as grey boxes until the page was scrolled to them. The
  app now tells the tab which pictures on screen, or on the screen
  under it, have no pixels (`Command::Pictures`); the tab asks the
  element itself, and shows Chrome the place of the first that is
  waiting (`Engine::peek`: scroll there, two animation frames, scroll
  back, in one call), with the others that fit in the same viewport.
  The page loads them and they are captured as any picture. The reading
  position does not move, in the view or in Chrome, and the app hears of
  no scroll. A browser-deferred `loading=lazy` picture on screen is also
  asked for however far it is from Chrome's view.
- **Bounded.** One peek a turn, a third of a second apart and only once
  the view rests; a picture's place is shown twice at most, so one whose
  load fails ends as its alt text and one the page never gives a source
  as its box, as before; at most eight pictures are asked about for a
  peek. Nothing is sent with pictures off, and no place is shown while a
  video is cast or in the pixel view, whose frames are of Chrome's
  viewport. Fixture `lazy-shelf.html`; tests over the scripted engine
  (which now models a script's lazy loading), the app, and a live
  Chrome.
- **A blank capture of a loaded picture is taken again.** Chrome
  decodes a picture it has only just loaded when it first paints it: its
  pixels taken at once, outside the viewport, were one flat colour, which
  was read as a load that ended empty, and the picture's box was dropped
  from the page for good. A flat capture of an `<img>` that has its
  picture is taken again after 0.4 s and 1.5 s; flat three times, it
  shows nothing, as before. A test.
- **A picture whose element the page replaces with a twin keeps its
  pixels.** Taking Chrome's pixels outside its viewport resizes the page
  for a moment, and a page that rebuilds a shelf on a resize then
  replaced the element just captured: a new node, so a new picture,
  captured in turn, the shelf rebuilt again, without end (a reading and
  a capture every two seconds, and the shelf's pictures grey for ever;
  measured on a live video site: 450 nodes added after each such
  capture, none after one inside the viewport). An `<img>` that is gone
  hands its still, and what was tried for it, to a new one with the same
  source at the same size: nothing is read or captured again, and the
  loop ends after its first turn. A test.
