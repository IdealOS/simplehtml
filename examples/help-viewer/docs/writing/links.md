# Links to the program

The program showing the help can be asked to do something by a link in a
scheme it chose. This viewer allows two, `app:` and `settings:`, and hands
them to a callback the program gives it, as IdealOS's Help opens an app or a
Settings pane.

## Try them

- [Open Mail](app:mail)
- [Open the Display settings](settings:display)

The bar says what the program was asked. The example program only prints
it.

## On other pages

Untrusted pages, such as email, can't use these schemes: simplehtml drops
their links. Only first-party pages, like these, keep them.
