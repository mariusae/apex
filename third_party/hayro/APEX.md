# hayro, as apex keeps it

This is the `hayro` crate, version 0.9.0, as published (MIT or
Apache-2.0: the licences are beside this file) -- the part of hayro
that draws a page with `vello_cpu`. Its reader (`hayro-syntax`) and
interpreter (`hayro-interpret`) are used as published.

It is kept here because apex-pdf needs two things of the renderer that
it has no way to be given from outside:

- **Decoded images kept** (`ImageCache`): a page of photographs is
  nearly all JPEG decoding, and the published renderer decodes every
  image every time the page is drawn.
- **A page drawn without the images it has not decoded**
  (`RenderSettings::skip_new_images`): the small stand-in of a page is
  wanted in a millisecond or two, text and lines, whatever pictures it
  has.

The first commit of this directory is the published source untouched,
so `git log -p third_party/hayro` is what apex changed. To move to a
newer hayro, copy its `src` over and apply those changes again.
