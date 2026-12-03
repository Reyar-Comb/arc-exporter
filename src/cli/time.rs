use std::time::Duration;

const FORMAT: &str = "expected seconds, milliseconds (47500ms), MM:SS or HH:MM:SS";

pub(super) fn parse(input: &str) -> Result<Duration, &'static str> {
    if let Some(ms) = input.strip_suffix("ms") {
        return ms
            .parse::<u64>()
            .map(Duration::from_millis)
            .map_err(|_| FORMAT);
    }

    let mut parts = input.rsplit(':');
    let seconds = parts.next().unwrap_or_default();
    let minutes = parts.next();
    let hours = parts.next();

    if parts.next().is_some()
        || seconds.is_empty()
        || !seconds.bytes().all(|c| c.is_ascii_digit() || c == b'.')
    {
        return Err(FORMAT);
    }

    let whole = |field: Option<&str>| -> Result<u64, &'static str> {
        let text = field.unwrap_or("0");
        if !text.bytes().all(|c| c.is_ascii_digit()) {
            return Err(FORMAT);
        }
        text.parse().map_err(|_| FORMAT)
    };

    let sec: f64 = seconds.parse().map_err(|_| FORMAT)?;
    let min = whole(minutes)?;
    let hr = whole(hours)?;
    if (minutes.is_some() && sec >= 60.) || (hours.is_some() && min >= 60) {
        return Err("minutes and seconds after a colon must be less than 60");
    }

    let prefix = hr
        .checked_mul(60)
        .and_then(|v| v.checked_add(min))
        .and_then(|v| v.checked_mul(60))
        .ok_or(FORMAT)?;
    let fractional = Duration::try_from_secs_f64(sec).map_err(|_| FORMAT)?;
    Duration::from_secs(prefix)
        .checked_add(fractional)
        .ok_or(FORMAT)
}
