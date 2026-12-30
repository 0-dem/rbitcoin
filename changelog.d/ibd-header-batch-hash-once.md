Changed

- **Each headers message is hashed once, before the IBD coordinator lock.** A batch of up to 2,000 headers was hashed again by almost every check while the header thread held the lock the block path also needs. The header thread now hashes and proof-checks the batch once before it takes the lock, and the checks read that result. What a batch is judged to be is unchanged (#2889).
