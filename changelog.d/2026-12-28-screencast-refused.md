### rs-rich-embed: a page's pictures no longer stop when it changes at the wrong moment (0.1.2)

- **A screencast Chrome refuses to start is started again.** A resize or
  a change of the shown area stops the screencast and starts it anew.
  When a navigation swapped the page's renderer between the two, Chrome
  took the stop and refused the start ("Not attached to an active page"),
  and nothing asked again: the view stayed blank, or as it was, until the
  next resize. The engine now asks again after 50 ms, then more slowly
  while it is still refused. Found by a live test that failed about once
  in a hundred runs.
