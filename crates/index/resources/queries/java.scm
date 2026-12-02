; codedon-index first-party tag query — Java.
;
; Derived from tree-sitter-java 0.23.5's `queries/tags.scm` (MIT), definitions only, with records,
; constructors and fields added. Methods carry their class container.

(class_declaration name: (identifier) @name) @definition.class
(interface_declaration name: (identifier) @name) @definition.interface
(enum_declaration name: (identifier) @name) @definition.enum
(annotation_type_declaration name: (identifier) @name) @definition.interface
(record_declaration name: (identifier) @name) @definition.struct

(method_declaration name: (identifier) @name) @definition.method
(constructor_declaration name: (identifier) @name) @definition.method
(field_declaration declarator: (variable_declarator name: (identifier) @name)) @definition.variable

; Methods with their container.
(class_declaration
  name: (identifier) @container
  body: (class_body
    (method_declaration name: (identifier) @name) @definition.method))
