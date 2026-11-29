//! API 0.2.20: `RateCarry::take_budget_milli`. A rate in thousandths of an item each second is paid
//! out tick by tick with an exact remainder: after any number of ticks the total is the exact
//! product, rounded down once.
use turts_sim::RateCarry;

/// Red on a build that rounds each tick (the sum drifts) or that drops the remainder.
#[test]
fn the_total_is_the_exact_rational_sum_at_every_tick_for_10000_ticks() {
    for hz in [1u16, 10, 20, 30, 60, 64, 65, 100, 240, 1000] {
        for milli in [1u64, 7, 333, 999, 1000, 1500, 1999, 2500, 12_345, 1_000_000] {
            let mut carry = RateCarry::default();
            let mut total = 0u128;
            for tick in 1..=10_000u128 {
                total += u128::from(carry.take_budget_milli(milli, hz).unwrap());
                let exact = u128::from(milli) * tick / (1000 * u128::from(hz));
                assert_eq!(total, exact, "hz {hz} milli {milli} tick {tick}");
            }
        }
    }
}

/// A whole rate in thousandths pays the same budget on every tick as the whole-rate form.
#[test]
fn a_whole_number_of_thousandths_pays_like_the_whole_rate() {
    for hz in [10u16, 20, 30] {
        for whole in [1u64, 5, 25] {
            let (mut old, mut new) = (RateCarry::default(), RateCarry::default());
            for tick in 0..2_000 {
                assert_eq!(
                    old.take_budget(whole, hz),
                    new.take_budget_milli(whole * 1000, hz),
                    "hz {hz} rate {whole} tick {tick}"
                );
            }
        }
    }
}

#[test]
fn a_zero_clock_is_refused_and_the_largest_rate_does_not_overflow() {
    let mut carry = RateCarry::default();
    assert!(carry.take_budget_milli(1, 0).is_err());
    assert_eq!(carry.take_budget_milli(u64::MAX, 1), Ok(u64::MAX / 1000));
    let mut carry = RateCarry::default();
    assert!(carry.take_budget_milli(u64::MAX, u16::MAX).is_ok());
}
