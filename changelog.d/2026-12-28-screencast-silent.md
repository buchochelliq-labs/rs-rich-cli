### rs-rich-embed: a page that sends no picture is asked again (0.1.2)

- **A screencast that starts and sends nothing is started again.** Chrome
  sends a page's first frame once, and a page that does not change sends no
  other. If that frame was lost around a navigation, the view stayed blank
  until the next resize. The engine now starts the screencast again when no
  frame has come a second after the start or a navigation, up to four times,
  waiting longer each time.
