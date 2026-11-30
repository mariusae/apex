# Third-party material in apex-mermaid

## Pele

The look of these diagrams follows Pele (<https://pele.run>), kepano's
Mermaid renderer, MIT licensed. No source file of Pele's is included, and
the layout code here is this crate's own; what was taken from reading
Pele's source is its visual design and the arithmetic that fixes it:

- the lengths: node padding, the gaps between nodes and ranks, cluster
  padding and where a cluster's title sits, corner radii, stroke widths,
  the sizes of arrowheads and the other end markers, the sizes of labels
  relative to the words (`src/layout/mod.rs`, `flow.rs`, `state.rs`,
  `class.rs`);
- the size of each flowchart node shape for its words (`flow.rs`, after
  Pele's `svg/shapes.ts`);
- how an edge is drawn between two points not in line: one S whose
  handles run along the flow, their reach given by Pele's `ease`
  (`graph.rs`: `ease`, `smooth`), and the self-loop's curve;
- the sequence diagram's spacing: how far apart each message and note
  wants its lifelines, how a need that spans several is shared out, and
  the vertical step of each kind of row and frame (`sequence.rs`, after
  Pele's `diagrams/sequence/render.ts`).

Pele's licence:

```
MIT License

Copyright (c) 2026 kepano

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
