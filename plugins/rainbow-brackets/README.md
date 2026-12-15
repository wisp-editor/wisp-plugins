# Rainbow Brackets

Enable the pack to color matching pairs of `()`, `[]` and `{}` in open
editors. The six colors repeat by nesting depth. A closing bracket that
doesn't match the innermost open bracket is red. Disable the pack to
restore the theme's punctuation colors.

This is a Wisp implementation of [Rainbow Brackets](https://marketplace.visualstudio.com/items?itemName=2gua.rainbow-brackets).
It requires Wisp plugin API 2.14.0 or later. Wisp adjusts the palette for
the editor background and skips strings and comments identified by the
grammar. Plain text uses literal brackets. The limit is 2 MiB per document.
