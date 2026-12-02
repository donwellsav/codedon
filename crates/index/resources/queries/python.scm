; codedon-index first-party tag query — Python.
;
; Derived from tree-sitter-python 0.25.0's `queries/tags.scm` (MIT), definitions only. Methods are
; captured with their class container so `Class.method` is renderable.

(class_definition name: (identifier) @name) @definition.class
(function_definition name: (identifier) @name) @definition.function
(decorated_definition (class_definition name: (identifier) @name) @definition.class)
(decorated_definition (function_definition name: (identifier) @name) @definition.function)
(module (expression_statement (assignment left: (identifier) @name) @definition.constant))

; Methods with their container.
(class_definition
  name: (identifier) @container
  body: (block
    (function_definition name: (identifier) @name) @definition.method))
