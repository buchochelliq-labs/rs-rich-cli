### rs-rich-embed: a page's dialogs and windows no longer wait unseen (0.1.2)

- **A script dialog is dismissed.** `alert`, `confirm` and `prompt` stop
  their page until they are answered, and the engine shows none of them,
  so every DevTools call to the page waited out its time. They are now
  dismissed as they open, in the page in front and in those behind it; a
  `beforeunload` question is answered yes, since the app asked to leave.
  A listener for `RichEmbed.dialogAnswered` is told, and an app that
  listens for `Page.javascriptDialogOpening` answers the front page's
  dialogs itself, as before.
- **A window a page opens is closed.** `window.open`, or a link with
  `target=_blank`, made a page that ran on with nothing showing it. Its
  address is in `Page.windowOpen`; an app that listens for
  `Target.targetCreated` keeps the windows.
