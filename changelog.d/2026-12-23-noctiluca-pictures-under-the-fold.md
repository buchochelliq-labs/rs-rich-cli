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
