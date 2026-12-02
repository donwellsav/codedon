; codedon-index first-party tag query — TypeScript.
;
; This is the regression test for research E79: `tree-sitter-typescript 0.23.2`'s published
; `queries/tags.scm` matches `function_signature` / `method_signature` / `abstract_class_declaration`
; / `interface_declaration` and **not** `function_declaration`, `class_declaration` or
; `method_definition`, so it extracts 0 definitions from 600 ordinary TypeScript files. Ours
; matches the real declaration nodes.

(function_declaration name: (identifier) @name) @definition.function
(function_signature name: (identifier) @name) @definition.function
(generator_function_declaration name: (identifier) @name) @definition.function

(class_declaration name: (type_identifier) @name) @definition.class
(abstract_class_declaration name: (type_identifier) @name) @definition.class
(interface_declaration name: (type_identifier) @name) @definition.interface
(enum_declaration name: (identifier) @name) @definition.enum
(type_alias_declaration name: (type_identifier) @name) @definition.type

(method_definition name: (property_identifier) @name) @definition.method
(method_signature name: (property_identifier) @name) @definition.method
(abstract_method_signature name: (property_identifier) @name) @definition.method

(module name: (identifier) @name) @definition.module
(internal_module name: (identifier) @name) @definition.module

(variable_declarator
  name: (identifier) @name
  value: (arrow_function)) @definition.function
(variable_declarator
  name: (identifier) @name
  value: (function_expression)) @definition.function
(lexical_declaration (variable_declarator name: (identifier) @name)) @definition.variable

; Class members with their container.
(class_declaration
  name: (type_identifier) @container
  body: (class_body
    (method_definition name: (property_identifier) @name) @definition.method))
