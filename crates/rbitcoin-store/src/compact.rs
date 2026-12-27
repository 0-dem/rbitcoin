//! Class A amount exponent and script-kind flags.
//!
//! CompactSize / ULEB128 live in `rbitcoin-primitives`. Flags collapse common
//! constant cases (final sequence, empty script/witness).

use crate::error::StoreError;
use rbitcoin_primitives::{
    read_compact_size, read_uleb128, write_compact_size, OP_EQUAL, OP_PUSHBYTES_75, OP_PUSHDATA1,
    OP_RETURN, OP_TRUE, P2A_SCRIPT, P2PKH_PREFIX, P2PKH_SUFFIX, P2SH_PREFIX, P2TR_PREFIX,
    P2WPKH_PREFIX, P2WSH_PREFIX,
};

/// Trailing decimal zeros stripped from a satoshi amount, capped at 9.
/// Nibble values 10–15 are Corrupt (soft-extend), not extra exponent.
pub const AMOUNT_EXP_MAX: u8 = 9;

#[doc(hidden)]
pub const POW10: [u64; (AMOUNT_EXP_MAX as usize) + 1] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
];

pub fn amount_exp_mantissa(sats: u64) -> (u8, u64) {
    if sats == 0 {
        return (0, 0);
    }
    let mut e = 0u8;
    let mut n = sats;
    while e < AMOUNT_EXP_MAX && n.is_multiple_of(10) {
        n /= 10;
        e += 1;
    }
    (e, n)
}

pub fn split_output_flags(flags: u8) -> Result<(u8, u8), StoreError> {
    let exp = flags >> 4;
    if exp > AMOUNT_EXP_MAX {
        return Err(StoreError::Corrupt("txout amount exp"));
    }
    Ok((flags & 0x0f, exp))
}

pub fn scale_amount_exp(exp: u8, mantissa: u64) -> Result<u64, StoreError> {
    if exp > AMOUNT_EXP_MAX {
        return Err(StoreError::Corrupt("txout amount exp"));
    }
    if mantissa == 0 {
        if exp != 0 {
            return Err(StoreError::Corrupt("txout amount exp"));
        }
        return Ok(0);
    }
    if exp < AMOUNT_EXP_MAX && mantissa.is_multiple_of(10) {
        return Err(StoreError::Corrupt("txout amount exp"));
    }
    mantissa
        .checked_mul(POW10[exp as usize])
        .ok_or(StoreError::Corrupt("output value too large"))
}

/// `(sats, uleb bytes)`. `buf` starts at the mantissa ULEB. Above `i64::MAX` is Corrupt.
pub fn decode_output_amount(exp: u8, buf: &[u8]) -> Result<(u64, usize), StoreError> {
    let (mantissa, n) = read_uleb128(buf)?;
    let v = scale_amount_exp(exp, mantissa)?;
    if v > i64::MAX as u64 {
        return Err(StoreError::Corrupt("output value too large"));
    }
    Ok((v, n))
}

/// Input record flags (schema v10).
pub mod input_flags {
    /// `sequence == 0xffff_ffff`
    pub const SEQ_FINAL: u8 = 1 << 0;
    /// Empty `script_sig`
    pub const EMPTY_SCRIPT: u8 = 1 << 1;
    /// Empty witness stack
    pub const EMPTY_WITNESS: u8 = 1 << 2;
    /// Legacy coinbase: no inline `create_fk` payload; `prev_index` is `u32::MAX`.
    /// New records leave the parent edge on `input.body` and set [`PREV_ON_INPUTS`] instead.
    pub const NULL_PREV: u8 = 1 << 3;
    /// Parent `create_fk` and vout are not in this record. They live on `input.body`.
    /// Bit 4 was v9 `LOCAL_PREV`, then reserved.
    pub const PREV_ON_INPUTS: u8 = 1 << 4;
    /// Bits 5–7 reserved (schema 17 freeze). Reject so a later Δfk writer
    /// cannot be silently misparsed.
    pub const RESERVED_HIGH: u8 = 0xE0;
}

/// Output record flags (schema v5).
pub mod output_flags {
    /// Empty scriptPubKey
    pub const EMPTY_SCRIPT: u8 = 1 << 0;
    /// Script is exactly `OP_TRUE` (0x51) — anyone-can-spend fixture
    pub const OP_TRUE: u8 = 1 << 1;
    /// `spender_field` is a `spent.ovf` list head (not a sole spending_tx_fk).
    pub const MULTI_SPENDER: u8 = 1 << 2;
}

/// Schema-17 `txout` script-kind nibble (bits 0–3 of the output flags byte).
pub const SCRIPT_KIND_V17_RAW: u8 = 0;
pub const SCRIPT_KIND_V17_EMPTY: u8 = 1;
pub const SCRIPT_KIND_V17_OP_TRUE: u8 = 2;
pub const SCRIPT_KIND_V17_P2PKH: u8 = 3;
pub const SCRIPT_KIND_V17_P2SH: u8 = 4;
pub const SCRIPT_KIND_V17_P2WPKH: u8 = 5;
pub const SCRIPT_KIND_V17_P2WSH: u8 = 6;
pub const SCRIPT_KIND_V17_P2TR: u8 = 7;
pub const SCRIPT_KIND_V17_OP_RETURN_PUSH: u8 = 8;
pub const SCRIPT_KIND_V17_P2A: u8 = 9;

pub(crate) const SCRIPT_KIND_V17_INLINE_MAX: usize = 258;

/// Classify a wire scriptPubKey into a v17 kind and template payload (no CompactSize).
pub fn classify_script(script: &[u8]) -> (u8, &[u8]) {
    if script.is_empty() {
        return (SCRIPT_KIND_V17_EMPTY, &[]);
    }
    if script == [OP_TRUE] {
        return (SCRIPT_KIND_V17_OP_TRUE, &[]);
    }
    if script == P2A_SCRIPT {
        return (SCRIPT_KIND_V17_P2A, &[]);
    }
    if script.len() == 25 && script.starts_with(&P2PKH_PREFIX) && script.ends_with(&P2PKH_SUFFIX) {
        return (SCRIPT_KIND_V17_P2PKH, &script[3..23]);
    }
    if script.len() == 23 && script.starts_with(&P2SH_PREFIX) && script[22] == OP_EQUAL {
        return (SCRIPT_KIND_V17_P2SH, &script[2..22]);
    }
    if script.len() == 22 && script.starts_with(&P2WPKH_PREFIX) {
        return (SCRIPT_KIND_V17_P2WPKH, &script[2..]);
    }
    if script.len() == 34 && script.starts_with(&P2WSH_PREFIX) {
        return (SCRIPT_KIND_V17_P2WSH, &script[2..]);
    }
    if script.len() == 34 && script.starts_with(&P2TR_PREFIX) {
        return (SCRIPT_KIND_V17_P2TR, &script[2..]);
    }
    if let Some(data) = canonical_op_return_push(script) {
        return (SCRIPT_KIND_V17_OP_RETURN_PUSH, data);
    }
    (SCRIPT_KIND_V17_RAW, script)
}

/// Expand a v17 kind + classify payload to the wire scriptPubKey.
pub fn expand_script_kind(kind: u8, payload: &[u8]) -> Result<Vec<u8>, StoreError> {
    let mut overflow = Vec::new();
    let mut script = Vec::new();
    visit_expanded_script_kind(kind, payload, None, &mut overflow, |s| {
        script = s.to_vec();
        Ok(())
    })?;
    Ok(script)
}

/// Write the on-disk v17 script payload (after the output value). Returns the kind.
pub fn encode_script_kind_v17(script: &[u8], out: &mut Vec<u8>) -> u8 {
    let (kind, payload) = classify_script(script);
    match kind {
        SCRIPT_KIND_V17_RAW | SCRIPT_KIND_V17_OP_RETURN_PUSH => {
            write_compact_size(out, payload.len() as u64);
            out.extend_from_slice(payload);
        }
        _ => out.extend_from_slice(payload),
    }
    kind
}

#[doc(hidden)]
pub fn span_fits(buf_len: usize, off: usize, n: u64) -> bool {
    match buf_len.checked_sub(off) {
        Some(rest) => n <= rest as u64,
        None => false,
    }
}

#[inline]
fn extract_v17_payload(kind: u8, buf: &[u8]) -> Result<(&[u8], usize), StoreError> {
    match kind {
        SCRIPT_KIND_V17_EMPTY | SCRIPT_KIND_V17_OP_TRUE | SCRIPT_KIND_V17_P2A => Ok((&[], 0)),
        SCRIPT_KIND_V17_P2PKH | SCRIPT_KIND_V17_P2SH | SCRIPT_KIND_V17_P2WPKH => {
            if buf.len() < 20 {
                return Err(StoreError::Corrupt("short v17 hash160 script payload"));
            }
            Ok((&buf[..20], 20))
        }
        SCRIPT_KIND_V17_P2WSH | SCRIPT_KIND_V17_P2TR => {
            if buf.len() < 32 {
                return Err(StoreError::Corrupt("short v17 hash256 script payload"));
            }
            Ok((&buf[..32], 32))
        }
        SCRIPT_KIND_V17_RAW | SCRIPT_KIND_V17_OP_RETURN_PUSH => {
            let (slen, n) = read_compact_size(buf)?;
            if kind == SCRIPT_KIND_V17_OP_RETURN_PUSH && !(1..=255).contains(&slen) {
                return Err(StoreError::Corrupt("v17 OP_RETURN push length"));
            }
            if !span_fits(buf.len(), n, slen) {
                return Err(StoreError::Corrupt("v17 script payload truncated"));
            }
            let slen = slen as usize;
            Ok((&buf[n..n + slen], n + slen))
        }
        _ => Err(StoreError::Corrupt("v17 reserved script kind")),
    }
}

#[inline]
fn visit_op_return_push(
    data: &[u8],
    secret: Option<&crate::store_secret::StoreSecret>,
    mut f: impl FnMut(&[u8]) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let slen = data.len();
    if slen == 0 || slen > 255 {
        return Err(StoreError::Corrupt("v17 OP_RETURN push length"));
    }
    if slen <= usize::from(OP_PUSHBYTES_75) {
        let mut out = [0u8; 77];
        out[0] = OP_RETURN;
        out[1] = slen as u8;
        out[2..2 + slen].copy_from_slice(data);
        if let Some(sec) = secret {
            sec.xor_bytes(0, &mut out[2..2 + slen]);
        }
        f(&out[..2 + slen])
    } else {
        let mut out = [0u8; SCRIPT_KIND_V17_INLINE_MAX];
        out[0] = OP_RETURN;
        out[1] = OP_PUSHDATA1;
        out[2] = slen as u8;
        out[3..3 + slen].copy_from_slice(data);
        if let Some(sec) = secret {
            sec.xor_bytes(0, &mut out[3..3 + slen]);
        }
        f(&out[..3 + slen])
    }
}

#[inline]
fn visit_expanded_script_kind(
    kind: u8,
    payload: &[u8],
    secret: Option<&crate::store_secret::StoreSecret>,
    overflow: &mut Vec<u8>,
    mut f: impl FnMut(&[u8]) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    match kind {
        SCRIPT_KIND_V17_EMPTY => {
            if !payload.is_empty() {
                return Err(StoreError::Corrupt("v17 empty script kind has payload"));
            }
            f(&[])
        }
        SCRIPT_KIND_V17_OP_TRUE => {
            if !payload.is_empty() {
                return Err(StoreError::Corrupt("v17 OP_TRUE kind has payload"));
            }
            f(&[OP_TRUE])
        }
        SCRIPT_KIND_V17_P2A => {
            if !payload.is_empty() {
                return Err(StoreError::Corrupt("v17 P2A kind has payload"));
            }
            f(&P2A_SCRIPT)
        }
        SCRIPT_KIND_V17_P2PKH => {
            let h = hash160_payload(payload)?;
            let mut out = [0u8; 25];
            out[0..3].copy_from_slice(&P2PKH_PREFIX);
            out[3..23].copy_from_slice(h);
            if let Some(sec) = secret {
                sec.xor_bytes(0, &mut out[3..23]);
            }
            out[23..25].copy_from_slice(&P2PKH_SUFFIX);
            f(&out)
        }
        SCRIPT_KIND_V17_P2SH => {
            let h = hash160_payload(payload)?;
            let mut out = [0u8; 23];
            out[0..2].copy_from_slice(&P2SH_PREFIX);
            out[2..22].copy_from_slice(h);
            if let Some(sec) = secret {
                sec.xor_bytes(0, &mut out[2..22]);
            }
            out[22] = OP_EQUAL;
            f(&out)
        }
        SCRIPT_KIND_V17_P2WPKH => {
            let h = hash160_payload(payload)?;
            let mut out = [0u8; 22];
            out[0..2].copy_from_slice(&P2WPKH_PREFIX);
            out[2..22].copy_from_slice(h);
            if let Some(sec) = secret {
                sec.xor_bytes(0, &mut out[2..22]);
            }
            f(&out)
        }
        SCRIPT_KIND_V17_P2WSH => {
            let h = hash256_payload(payload)?;
            let mut out = [0u8; 34];
            out[0..2].copy_from_slice(&P2WSH_PREFIX);
            out[2..34].copy_from_slice(h);
            if let Some(sec) = secret {
                sec.xor_bytes(0, &mut out[2..34]);
            }
            f(&out)
        }
        SCRIPT_KIND_V17_P2TR => {
            let h = hash256_payload(payload)?;
            let mut out = [0u8; 34];
            out[0..2].copy_from_slice(&P2TR_PREFIX);
            out[2..34].copy_from_slice(h);
            if let Some(sec) = secret {
                sec.xor_bytes(0, &mut out[2..34]);
            }
            f(&out)
        }
        SCRIPT_KIND_V17_OP_RETURN_PUSH => visit_op_return_push(payload, secret, f),
        SCRIPT_KIND_V17_RAW => match secret {
            None => f(payload),
            Some(sec) if payload.len() <= SCRIPT_KIND_V17_INLINE_MAX => {
                let mut out = [0u8; SCRIPT_KIND_V17_INLINE_MAX];
                out[..payload.len()].copy_from_slice(payload);
                sec.xor_bytes(0, &mut out[..payload.len()]);
                f(&out[..payload.len()])
            }
            Some(sec) => {
                overflow.clear();
                overflow.extend_from_slice(payload);
                sec.xor_bytes(0, overflow);
                f(overflow)
            }
        },
        _ => Err(StoreError::Corrupt("v17 reserved script kind")),
    }
}

#[inline]
pub(crate) fn visit_script_kind_v17(
    kind: u8,
    buf: &[u8],
    secret: Option<&crate::store_secret::StoreSecret>,
    overflow: &mut Vec<u8>,
    f: impl FnMut(&[u8]) -> Result<(), StoreError>,
) -> Result<usize, StoreError> {
    let (payload, used) = extract_v17_payload(kind, buf)?;
    visit_expanded_script_kind(kind, payload, secret, overflow, f)?;
    Ok(used)
}

pub(crate) fn decode_script_kind_v17_secret(
    kind: u8,
    buf: &[u8],
    secret: Option<&crate::store_secret::StoreSecret>,
) -> Result<(Vec<u8>, usize), StoreError> {
    let (payload, used) = extract_v17_payload(kind, buf)?;
    if kind == SCRIPT_KIND_V17_RAW {
        let mut script = payload.to_vec();
        if let Some(sec) = secret {
            sec.xor_bytes(0, &mut script);
        }
        return Ok((script, used));
    }
    let mut overflow = Vec::new();
    let mut script = Vec::new();
    visit_expanded_script_kind(kind, payload, secret, &mut overflow, |s| {
        script = s.to_vec();
        Ok(())
    })?;
    Ok((script, used))
}

/// Read an on-disk v17 script payload and expand it to the wire scriptPubKey.
pub fn decode_script_kind_v17(kind: u8, buf: &[u8]) -> Result<(Vec<u8>, usize), StoreError> {
    decode_script_kind_v17_secret(kind, buf, None)
}

#[doc(hidden)]
pub fn hash160_payload(payload: &[u8]) -> Result<&[u8], StoreError> {
    if payload.len() != 20 {
        return Err(StoreError::Corrupt("v17 script kind expects 20-byte hash"));
    }
    Ok(payload)
}

#[doc(hidden)]
pub fn hash256_payload(payload: &[u8]) -> Result<&[u8], StoreError> {
    if payload.len() != 32 {
        return Err(StoreError::Corrupt("v17 script kind expects 32-byte hash"));
    }
    Ok(payload)
}

/// Canonical single-push `OP_RETURN`: direct push 1..=75, or PUSHDATA1 only when n≥76.
#[doc(hidden)]
pub fn canonical_op_return_push(script: &[u8]) -> Option<&[u8]> {
    if script.first() != Some(&OP_RETURN) {
        return None;
    }
    let rest = &script[1..];
    let n0 = *rest.first()?;
    if (1..=OP_PUSHBYTES_75).contains(&n0) {
        let n = n0 as usize;
        if rest.len() == 1 + n {
            return Some(&rest[1..]);
        }
        return None;
    }
    if n0 == OP_PUSHDATA1 && rest.len() >= 2 {
        let n = rest[1] as usize;
        if n >= 76 && rest.len() == 2 + n {
            return Some(&rest[2..]);
        }
    }
    None
}

#[doc(hidden)]
pub fn encode_op_return_push(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    let mut script = Vec::new();
    visit_op_return_push(data, None, |s| {
        script = s.to_vec();
        Ok(())
    })?;
    Ok(script)
}

/// On-disk payload length for a v17 script kind (no expand).
pub fn script_kind_v17_disk_used(kind: u8, buf: &[u8]) -> Result<usize, StoreError> {
    Ok(extract_v17_payload(kind, buf)?.1)
}
