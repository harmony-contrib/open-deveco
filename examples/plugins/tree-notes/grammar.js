// Tree Notes is a compact key/value language for the grammar plugin example.
module.exports = grammar({
  name: "tree_notes",
  extras: $ => [/\s/, $.comment],
  word: $ => $.identifier,

  rules: {
    source_file: $ => repeat($._statement),
    _statement: $ => choice($.group, $.entry, $.arkts_block),

    group: $ => seq(
      "group", field("name", $.identifier),
      "{", repeat($._statement), "}",
    ),

    entry: $ => seq(
      field("name", $.identifier), "=",
      field("value", choice($.string, $.number, $.boolean)),
    ),

    arkts_block: $ => seq(
      "arkts", "```", field("code", $.arkts_content), "```",
    ),
    arkts_content: _ => token.immediate(/[^`]+/),

    identifier: _ => /[A-Za-z_\u3400-\u9fff][A-Za-z_0-9\u3400-\u9fff-]*/,
    string: _ => /"([^"\\\n]|\\.)*"/,
    number: _ => /-?[0-9]+(\.[0-9]+)?/,
    boolean: _ => choice("true", "false"),
    comment: _ => /#[^\n]*/,
  },
});
