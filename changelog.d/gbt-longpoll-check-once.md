Fixed

- **A `getblocktemplate` longpoll that fails the mainnet peer or IBD check returns that error.** If a peer connected or IBD ended while the call waited to run, the node ran the check again and could wait up to 120 s before returning. The call now returns the `-9` or `-10` error it first hit, as Core does, since Core checks once before the wait.
