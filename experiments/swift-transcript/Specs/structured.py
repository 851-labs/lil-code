#!/usr/bin/env python3
"""Original cross-product tests of labels, containers and fences against MarkdownBlocks."""
import itertools
import json

groups = {
    "labels": [
        [
            "www.site.com", "https://example.org/東京?a=b&x=1", "name@eg.com", "<http://site.org>",
            "[eg](http://example.org)", "[x][y]", "[y]", "![](/x)", "![**bold**](/x)", "a*b*c",
            "foo_bar", "‘a’", "é🐈", "a\u0301", "***nested***", "foo\\_bar", "~~dead~~", "\t",
            "**I**", "𐐀", "\\*fake\\*", "a\0b", "&amp;",
        ],
        [
            "{}", "**{}**", "~~~{}~~~", "*{}*", "__{}__", "_{}_", "~~{}~~", "abc {}!", "[{}](url)",
            "![]({})", "![{}](u)", "[{}](u)\n\n[y]: x", "{}\n\n[y]: x", "| {} | b |\n|---|---|\n| a | b |",
            "\n> {}\n>\n", "💡{}👩", "*a {} b*", "[{}][y]\n\n[y]: x",
        ],
    ],
    "container": [
        [
            "Hello", "*a*", "four    words", "## Heading", "", "`a`", "    let n = 1", "[**code**](u)",
            "- item", "- [x] task", "~~~swift", "    ~~~", "> quote", "#", "---", "[x]: foo",
            "x | y", "```js",
        ],
        [
            "- {}", "+ {}", "1) {}", "> {}", "> - {}", "- > {}", "11. {}", "- [ ] {}", "> 1. {}",
            "    {}", ">\t{}", "-\t{}",
        ],
        [
            "\nnext", "\n   next", "\n  > next", "\n\nnext", "\n    next", "\n\n    next", "\n- other",
            "\n> next", "\n===", "\n---", "\n```", "\n~~~", "\n:--- | ---:", "\n[link](dest)",
        ],
    ],
    "fences": [
        ["swift", 'swift filename="x"', " js", "\tpython", "rust\tfilename", "py&amp;", "a\\+", "é", "ts \t", ""],
        ["~~~{}", "```{}", " ````{}", "   ~~~{}", "    ```{}"],
        [
            "\nlet x = 1\n```", "\nabc\n~~~", "\n\t a\r\n    b\r\n", "\n    c\r\n\n```", "\na\0b",
            "\n\0\0\n~~~", "\n    \n```", "\n  \n   ~~~",
        ],
    ],
}

for group, sets in groups.items():
    for i, (inner, outer, *after) in enumerate(itertools.product(*sets)):
        source = outer.format(inner) + "".join(after)
        print(json.dumps(dict(suite=group, section="structured", example=i, markdown=source)))
