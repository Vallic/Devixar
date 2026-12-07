; Terraform / HCL highlighting for Devixar. Earlier patterns win.

(comment) @comment

; `resource "aws_instance" "web" {`: the block type.
(block (identifier) @type)
(attribute (identifier) @property)
(function_call (identifier) @function)
(get_attr (identifier) @property)
(variable_expr (identifier) @variable)

(string_lit) @string
(template_literal) @string
(heredoc_identifier) @punctuation.delimiter
(heredoc_start) @punctuation.delimiter
(numeric_lit) @number
(bool_lit) @boolean
(null_lit) @constant

(template_interpolation_start) @punctuation.special
(template_interpolation_end) @punctuation.special
(template_directive_start) @punctuation.special
(template_directive_end) @punctuation.special
(quoted_template_start) @string
(quoted_template_end) @string

["for" "endfor" "in" "if" "else" "endif"] @keyword

["=" "==" "!=" "<" "<=" ">" ">=" "&&" "||" "!" "+" "-" "*" "/" "%" "?" ":" "=>"] @operator
["{" "}" "[" "]" "(" ")"] @punctuation.bracket
["." ".*" "," "[*]"] @punctuation.delimiter
