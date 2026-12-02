; codedon-index first-party tag query — TSX.
;
; The TSX grammar is the TypeScript grammar plus JSX nodes; the definition nodes are identical.
; Kept as its own file (rather than a `#[path]` include) so a TSX-specific node rename shows up as
; a query diff, which is the grammar-upgrade review rule (research §2.1).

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

(class_declaration
  name: (type_identifier) @container
  body: (class_body
    (method_definition name: (property_identifier) @name) @definition.method))
