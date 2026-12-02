; codedon-index first-party tag query — JavaScript/JSX.
;
; Derived from tree-sitter-javascript 0.25.0's `queries/tags.scm` (MIT), definitions only. This is
; the reference query the pack is modelled on: declarations, classes, methods, and the extremely
; common `const f = () => {}` form.

(function_declaration name: (identifier) @name) @definition.function
(generator_function_declaration name: (identifier) @name) @definition.function
(class_declaration name: (identifier) @name) @definition.class
(class name: (identifier) @name) @definition.class
(method_definition name: (property_identifier) @name) @definition.method

(variable_declarator
  name: (identifier) @name
  value: (arrow_function)) @definition.function
(variable_declarator
  name: (identifier) @name
  value: (function_expression)) @definition.function
(variable_declarator
  name: (identifier) @name
  value: (generator_function)) @definition.function

(lexical_declaration (variable_declarator name: (identifier) @name)) @definition.variable
(variable_declaration (variable_declarator name: (identifier) @name)) @definition.variable

; Class methods with their container.
(class_body
  (method_definition name: (property_identifier) @name) @definition.method)
