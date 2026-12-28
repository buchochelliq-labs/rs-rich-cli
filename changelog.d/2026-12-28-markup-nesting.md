### rs-rich: deeply nested markup parameters are an error (0.1.2)

- **More than 200 brackets open at once in a `[@handler(…)]` tag's parameters
  are a markup error**, "too many nested parentheses", as in Python `rich`.
  Tens of thousands of them used to end the program.
