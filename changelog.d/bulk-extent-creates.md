Fixed

- **Scripthash keys streamed during cold materialize now record their create
  count on their last page.** Without it, the first `create_count()` and the
  first append on each such key decoded the key's whole page chain to count
  its entries (#2889).
