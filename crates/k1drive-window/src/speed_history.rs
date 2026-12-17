//! The last two minutes of one account's transfers, one sample a second, for the charts on
//! Status: [`SpeedHistory`].

use std::collections::VecDeque;

/// How many samples a series keeps: two minutes, one a second.
pub const LENGTH: usize = 120;

/// One of the four series a chart draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Series {
    DownloadSpeed,
    UploadSpeed,
    ActiveDownloads,
    ActiveUploads,
}

/// Four series of [`LENGTH`] samples, all 0 at first: the download and upload speeds and the
/// files downloading and uploading. An idle history that stays idle does not move.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeedHistory {
    series: [VecDeque<f64>; 4],
}

impl Default for SpeedHistory {
    fn default() -> Self {
        let zeros: VecDeque<f64> = std::iter::repeat_n(0.0, LENGTH).collect();
        Self { series: [zeros.clone(), zeros.clone(), zeros.clone(), zeros] }
    }
}

impl SpeedHistory {
    /// Takes this second's values, in [`Series`]' order; whether anything moved. Nothing moves
    /// while every value is 0 and every sample was.
    pub fn sample(&mut self, now: [f64; 4]) -> bool {
        let moved = now.iter().any(|value| *value != 0.0) || self.series.iter().flatten().any(|sample| *sample != 0.0);
        if !moved {
            return false;
        }
        for (series, value) in self.series.iter_mut().zip(now) {
            series.pop_front();
            series.push_back(value);
        }
        true
    }

    /// The samples of one series, oldest first.
    pub fn samples(&self, series: Series) -> &VecDeque<f64> {
        &self.series[series as usize]
    }

    /// The highest sample of a series; 0 for an idle one.
    pub fn peak(&self, series: Series) -> f64 {
        self.samples(series).iter().copied().fold(0.0, f64::max)
    }

    /// A chart's line through the series, as SVG path commands in a 1000 × 1000 box with 0 at
    /// the bottom and the series' peak at the top, a little in from either edge so that a line
    /// there shows.
    pub fn line(&self, series: Series) -> String {
        let samples = self.samples(series);
        let peak = self.peak(series);
        let peak = if peak > 0.0 { peak } else { 1.0 };
        let step = 1000.0 / (samples.len() - 1) as f64;
        let mut path = String::new();
        for (i, value) in samples.iter().enumerate() {
            let x = i as f64 * step;
            let y = 995.0 - value / peak * 990.0;
            path.push_str(&format!("{}{x:.1} {y:.1} ", if i == 0 { "M " } else { "L " }));
        }
        path
    }

    /// The area under [`line`](Self::line), closed along the bottom.
    pub fn area(&self, series: Series) -> String {
        format!("{}L 1000 1000 L 0 1000 Z", self.line(series))
    }
}

#[cfg(test)]
mod tests;
