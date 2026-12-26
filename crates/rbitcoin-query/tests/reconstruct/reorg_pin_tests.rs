use bitcoin::hashes::Hash;
use rbitcoin_consensus::{genesis_block, mine_empty_regtest, ChainParams, Milestone};
use rbitcoin_primitives::Height;
use rbitcoin_query::chain_view::after_next_height_of_hash_hit;
use rbitcoin_query::testutil::tiny_query_labeled;

#[test]
fn reconstruct_block_by_hash_does_not_return_replacement_block_on_reorg() {
    let _gate = rbitcoin_consensus::script_pool::steal_test_gate();
    let (_dir, q) = tiny_query_labeled("reconstruct-by-hash-reorg");
    let params = ChainParams::regtest();
    let ms = Milestone::height(u32::MAX);
    let genesis = genesis_block(&params);
    rbitcoin_query::accept_and_connect_block(&q, &params, Height(0), &genesis, ms).unwrap();

    let block_a = mine_empty_regtest(genesis.block_hash(), genesis.header.time + 600, 1);
    let block_b = mine_empty_regtest(genesis.block_hash(), genesis.header.time + 1200, 1);
    assert_ne!(block_a.block_hash(), block_b.block_hash());
    let hash_a = block_a.block_hash().to_byte_array();
    let hash_b = block_b.block_hash().to_byte_array();

    rbitcoin_query::accept_and_connect_block(&q, &params, Height(1), &block_a, ms).unwrap();
    let stable = q
        .reconstruct_block_by_hash(&hash_a)
        .unwrap()
        .expect("active block A must reconstruct");
    assert_eq!(stable.block_hash(), block_a.block_hash());

    let params_reorg = params.clone();
    let block_b_reorg = block_b.clone();
    after_next_height_of_hash_hit(move |q| {
        q.disconnect_tip().unwrap();
        rbitcoin_query::accept_and_connect_block(q, &params_reorg, Height(1), &block_b_reorg, ms)
            .unwrap();
    });
    assert!(
        q.reconstruct_block_by_hash(&hash_a).unwrap().is_none(),
        "reconstruct_block_by_hash must not return replacement block B after reorg"
    );

    let stable_b = q
        .reconstruct_block_by_hash(&hash_b)
        .unwrap()
        .expect("active replacement block B must reconstruct");
    assert_eq!(stable_b.block_hash(), block_b.block_hash());

    // Disconnect without replacement: height 1 vanishes after height_of_hash.
    after_next_height_of_hash_hit(|q| {
        q.disconnect_tip().unwrap();
    });
    assert!(
        q.reconstruct_block_by_hash(&hash_b).unwrap().is_none(),
        "reconstruct_block_by_hash must return None when tip shrinks past height"
    );
}

/// `getheaders` and `getblocks` replies: the tip and the locator are read
/// before the walk, and a reorg lands in between.
#[test]
fn headers_after_locator_stops_where_a_reorg_cut_the_chain() {
    let _gate = rbitcoin_consensus::script_pool::steal_test_gate();
    let (_dir, q) = tiny_query_labeled("headers-after-locator-reorg");
    let params = ChainParams::regtest();
    let ms = Milestone::height(u32::MAX);
    let genesis = genesis_block(&params);
    rbitcoin_query::accept_and_connect_block(&q, &params, Height(0), &genesis, ms).unwrap();
    let branch = |spacing: u32| {
        let mut prev = genesis.header;
        [1u32, 2, 3].map(|h| {
            let b = mine_empty_regtest(prev.block_hash(), prev.time + spacing, h);
            prev = b.header;
            b
        })
    };
    let a = branch(600);
    let b = branch(1200);
    let connect = {
        let params = params.clone();
        move |q: &rbitcoin_query::Query, blocks: &[bitcoin::Block]| {
            for (h, block) in (1u32..).zip(blocks) {
                rbitcoin_query::accept_and_connect_block(q, &params, Height(h), block, ms).unwrap();
            }
        }
    };
    let cut = |q: &rbitcoin_query::Query, n: usize| {
        for _ in 0..n {
            q.disconnect_tip().unwrap();
        }
    };
    let zero = bitcoin::BlockHash::from_byte_array([0; 32]);
    connect(&q, &a);

    // The branch after the locator is replaced: its headers do not extend
    // the block the peer named.
    let (swap, to) = (connect.clone(), b.clone());
    after_next_height_of_hash_hit(move |q| {
        cut(q, 3);
        swap(q, &to);
    });
    let got = q
        .headers_after_locator(&[a[0].block_hash()], zero, 2000)
        .unwrap();
    assert_eq!(got, [], "no header of the other branch");

    // The chain is shorter than the tip the walk started with.
    after_next_height_of_hash_hit(move |q| cut(q, 2));
    let got = q
        .headers_after_locator(&[genesis.block_hash()], zero, 2000)
        .unwrap();
    assert_eq!(got, [b[0].header], "what is left of the branch");
    cut(&q, 1);
    connect(&q, &b);

    // An empty locator asks for the stop block alone.
    let (swap, to) = (connect.clone(), a.clone());
    after_next_height_of_hash_hit(move |q| {
        cut(q, 3);
        swap(q, &to);
    });
    let got = q
        .headers_after_locator(&[], b[2].block_hash(), 2000)
        .unwrap();
    assert_eq!(got, [], "not the block that took its height");
    after_next_height_of_hash_hit(move |q| cut(q, 1));
    let got = q
        .headers_after_locator(&[], a[2].block_hash(), 2000)
        .unwrap();
    assert_eq!(got, [], "a block that left the chain");
}
