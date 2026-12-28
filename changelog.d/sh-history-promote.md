### Changed

- A history scripthash can be installed, appended, and suffix-unlinked without dropping its chain stats. A suffix unlink applies its totals only when every named row is removed. A full drop on the disconnect path waits until the tip shrink is durable. Create-only keys stay on the old path. The store schema is unchanged, so this still does not write the first `ver=3` page during connect.
