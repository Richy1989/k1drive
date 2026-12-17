//! A number of bytes as the Qt window wrote it (`QLocale::formattedDataSize`, IEC units): "512
//! bytes", "1.50 KiB", "812.00 MiB"; with no decimals for a chart's scale: "2 MiB".

const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

/// `bytes` with two decimals in the largest unit it fills.
pub fn text(bytes: u64) -> String {
    with_decimals(bytes, 2)
}

/// `bytes` with `decimals` decimals in the largest unit it fills; bytes themselves have none.
pub fn with_decimals(bytes: u64, decimals: usize) -> String {
    // log2(bytes) / 10, as Qt counts it.
    let power = if bytes == 0 { 0 } else { (63 - bytes.leading_zeros() as usize) / 10 };
    if power == 0 {
        return format!("{bytes} bytes");
    }
    let value = bytes as f64 / 1024f64.powi(power as i32);
    format!("{value:.decimals$} {}", UNITS[power - 1])
}

#[cfg(test)]
mod tests;
