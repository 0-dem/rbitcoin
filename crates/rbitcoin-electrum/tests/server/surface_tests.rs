use rbitcoin_electrum::server::*;
use serde_json::json;

#[test]
fn electrum_perf_window_resets_and_totals_keep_the_note() {
    const NOTE: u64 = 1_000_000_000;
    let _ = sample_reset_perf();
    let before = perf_totals();
    meter_dispatch_wall(NOTE);
    let window = sample_reset_perf();
    let after = perf_totals();
    assert!(window.0 >= 1 && window.1 >= NOTE && window.2 >= NOTE);
    assert!(after.0 > before.0);
    assert!(after.1 >= before.1.saturating_add(NOTE));
}

#[test]
fn silent_payment_log_drops_the_scan_secret() {
    let secret = "ab".repeat(32);
    let key_secret = "cd".repeat(32);
    let val_secret = "ef".repeat(32);
    for method in [
        "blockchain.silentpayments.subscribe",
        "blockchain.silentpayments.unsubscribe",
    ] {
        let line = params_for_log(method, &json!([secret, "02ff", 1]));
        assert!(!line.contains(&secret), "{method}: {line}");
        assert!(line.contains("<redacted>"), "{method}: {line}");

        let mistyped = "not-64-hex-scan-secret";
        let line = params_for_log(method, &json!([mistyped, "02ff"]));
        assert!(!line.contains(mistyped), "{method}: {line}");
        assert!(line.contains("<redacted>"), "{method}: {line}");
    }

    let prefixed = format!("0x{val_secret}");
    let obj = params_for_log(
        "blockchain.silentpayments.unsubscribe",
        &json!({ key_secret.clone(): prefixed.clone(), "ok": "short" }),
    );
    assert!(!obj.contains(&key_secret), "{obj}");
    assert!(!obj.contains(&val_secret), "{obj}");
    assert!(!obj.contains("short"), "{obj}");
    assert!(obj.contains(r#""<redacted>":"<redacted>""#), "{obj}");
    assert!(obj.contains(r#""ok":"<redacted>""#), "{obj}");

    let big_tail = "z".repeat(200_000);
    let capped = params_for_log(
        "blockchain.silentpayments.subscribe",
        &json!([secret, big_tail]),
    );
    assert!(
        capped.len() <= 4 * rbitcoin_log::PARAMS_MAX,
        "{}",
        capped.len()
    );
    assert!(!capped.contains(&secret), "{capped}");
    assert!(capped.starts_with(r#"["<redacted>","#), "{capped}");
}
