;; From tree-sitter-nginx (https://github.com/opa-oz/tree-sitter-nginx), MIT License,
;; Copyright (c) 2024 Vladimir Levin. The crate does not export its queries.

(comment) @comment @spell

(value) @variable

;; Directive names as keywords (upstream: @attribute, which themes leave plain).
(attribute (keyword) @keyword)

[
  (location_modifier)
  "="
] @operator

[
  (keyword)
  "location"
] @keyword

[
  "if"
  "map"
] @keyword.conditional

(directive (keyword) @constant)

(boolean) @boolean

[
  (auto)
  (constant)
  (level)
  (connection_method)
  (var)
  condition: (condition)
] @variable.builtin

[
  (string_literal)
  (quoted_string_literal)
  (file)
  (mask)
] @string

(directive (variable) @variable.parameter)

(directive (variable (keyword) @variable.parameter))

(location_route) @string.special
";" @punctuation.delimiter

[
  (numeric_literal)
  (time)
  (size)
  (cpumask)
] @number

[
  "{"
  "}"
] @punctuation.bracket
