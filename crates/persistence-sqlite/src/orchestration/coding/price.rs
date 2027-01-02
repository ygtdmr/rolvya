//! The most that one model call can cost. It is calculated before the call from
//! reviewed prices and the size of the exact request. It is a reservation, not a
//! measured charge and not a limit that the provider enforces.
use super::*;
use crate::controller_keys::worker_auth::aws_fargate::execution::UnitRate;
/// Largest answer that a call asks for. Hidden reasoning counts as output.
pub(crate) const MAX_OUTPUT_TOKENS: u32 = 8192;
/// Room for input that the provider adds itself, such as its tool instructions.
const ADDED_INPUT_TOKENS: u64 = 2048;
/// Prices of one model. Holding them grants nothing: no production path installs
/// them, and without them every call is refused.
#[derive(Debug, Clone)]
pub struct ModelPrice {
    pub provider: String,
    pub model: String,
    /// Highest price at which any input token of these requests can be billed. This
    /// includes cache writes that the provider makes without being asked.
    pub input: UnitRate,
    /// Price of output tokens, hidden reasoning included.
    pub output: UnitRate,
    /// Largest prompt for which these prices hold. Some models cost more above it.
    pub input_limit: u64,
    pub observed_at: i64,
    pub expires_at: i64,
}
/// What the controller knows about a request before it sends it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CallSize {
    pub request_bytes: u64,
    /// Output tokens of the earlier calls. Their hidden reasoning can return as
    /// input that the request shows only in encrypted form.
    pub earlier_output: u64,
}
impl ModelPrice {
    pub(super) fn maximum(
        &self,
        provider: &str,
        model: &str,
        size: CallSize,
        currency: rolvya_domain::money::Currency,
        now: i64,
    ) -> Result<i64, OrchestrationError> {
        use OrchestrationError::LimitExceeded as Exceeded;
        if self.provider != provider
            || self.model != model
            || self.input.charge.currency() != currency
            || self.output.charge.currency() != currency
        {
            return Err(OrchestrationError::ScopeMismatch);
        }
        if self.observed_at < 0
            || now < self.observed_at
            || now >= self.expires_at
            || self.expires_at - self.observed_at > 86400
            || [self.input, self.output]
                .iter()
                .any(|r| r.units == 0 || r.charge.minor_units() <= 0)
        {
            return Err(OrchestrationError::VerificationUnavailable);
        }
        // A token stands for at least one byte of the request, so its bytes are an
        // upper bound for the tokens that they become.
        let input = size
            .request_bytes
            .checked_add(size.earlier_output)
            .and_then(|n| n.checked_add(ADDED_INPUT_TOKENS))
            .filter(|n| *n <= self.input_limit)
            .ok_or(Exceeded)?;
        let part = |tokens: u64, rate: UnitRate, other: UnitRate| {
            u128::from(tokens)
                .checked_mul(rate.charge.minor_units() as u128)?
                .checked_mul(u128::from(other.units))
        };
        let units = u128::from(self.input.units) * u128::from(self.output.units);
        let total = part(input, self.input, self.output)
            .zip(part(u64::from(MAX_OUTPUT_TOKENS), self.output, self.input))
            .and_then(|(a, b)| a.checked_add(b))
            .ok_or(Exceeded)?;
        i64::try_from(total.div_ceil(units)).map_err(|_| Exceeded)
    }
}
#[cfg(test)]
pub(crate) fn fixture(
    provider: &str,
    model: &str,
    input: i64,
    output: i64,
    now: i64,
) -> ModelPrice {
    use rolvya_domain::money::{Currency, Money};
    let rate = |minor| UnitRate {
        charge: Money::new(minor, Currency::new("USD").unwrap()).unwrap(),
        units: 1_000_000,
    };
    ModelPrice {
        provider: provider.into(),
        model: model.into(),
        input: rate(input),
        output: rate(output),
        input_limit: 100_000,
        observed_at: now,
        expires_at: now + 3600,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rolvya_domain::money::{Currency, Money};
    fn usd() -> Currency {
        Currency::new("USD").unwrap()
    }
    fn size(request_bytes: u64, earlier_output: u64) -> CallSize {
        CallSize {
            request_bytes,
            earlier_output,
        }
    }
    #[test]
    fn model_call_maximum_covers_request_hidden_reasoning_and_full_answer() {
        // 200 and 1000 cents for a million tokens of input and output.
        let p = fixture("anthropic", "m", 200, 1000, 10);
        let most = |s| p.maximum("anthropic", "m", s, usd(), 10);
        // (0 + 2048) * 200 + 8192 * 1000 = 8.6016 cents
        assert_eq!(most(size(0, 0)).unwrap(), 9);
        // (65536 + 2048) * 200 + 8192 * 1000 = 21.7088 cents
        assert_eq!(most(size(65536, 0)).unwrap(), 22);
        // (65536 + 8192 + 2048) * 200 + 8192 * 1000 = 23.3472 cents
        assert_eq!(most(size(65536, 8192)).unwrap(), 24);
    }
    #[test]
    fn model_call_maximum_is_refused_without_valid_prices_for_exactly_this_model() {
        let p = fixture("anthropic", "m", 200, 1000, 10);
        let most = |p: &ModelPrice, s, now| p.maximum("anthropic", "m", s, usd(), now);
        assert!(p.maximum("openai", "m", size(1, 0), usd(), 10).is_err());
        assert!(p.maximum("anthropic", "n", size(1, 0), usd(), 10).is_err());
        let euro = Currency::new("EUR").unwrap();
        assert!(p.maximum("anthropic", "m", size(1, 0), euro, 10).is_err());
        assert!(most(&p, size(1, 0), 9).is_err());
        assert!(most(&p, size(1, 0), 3609).is_ok());
        assert!(most(&p, size(1, 0), 3610).is_err());
        assert!(most(&p, size(100_000 - 2048, 0), 10).is_ok());
        assert!(most(&p, size(100_000 - 2047, 0), 10).is_err());
        assert!(most(&p, size(u64::MAX, 1), 10).is_err());
        let free = UnitRate {
            charge: Money::new(0, usd()).unwrap(),
            units: 1,
        };
        for change in [
            |p: &mut ModelPrice, _| p.expires_at = p.observed_at + 86401,
            |p: &mut ModelPrice, _| p.input.units = 0,
            |p: &mut ModelPrice, free| p.input = free,
            |p: &mut ModelPrice, free| p.output = free,
        ] {
            let mut p = p.clone();
            change(&mut p, free);
            assert!(most(&p, size(1, 0), 10).is_err());
        }
    }
}
