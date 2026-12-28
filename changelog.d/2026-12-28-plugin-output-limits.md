### rs-rich-ext: runtime plugin output is bounded and cleaned further (0.1.2)

- **`sanitize_ansi_for_decoder` takes linear time.** Many operating system
  command introducers with no terminator on one line made it look through the
  rest of the line for each; it now looks once. The output is the same.
- **`fence-markup` output has tag limits.** Markup of more than 10,000 tags,
  with more than 100 open at once, or with more than 100 parentheses in an
  `[@handler=…]` tag, is shown as plain text. The time to render markup grows
  with the first two multiplied.
- **Bidirectional controls are shown.** Runtime plugin output of every kind,
  and `log_stream::Record::sanitize`, now write them as `\u{202E}`, as the
  other untrusted text does.
