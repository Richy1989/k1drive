use super::*;

#[test]
fn an_idle_history_does_not_move() {
    let mut history = SpeedHistory::default();
    assert!(!history.sample([0.0; 4]));
    assert!(history.samples(Series::DownloadSpeed).iter().all(|sample| *sample == 0.0));
}

#[test]
fn a_sample_moves_every_series_and_decays_to_zero() {
    let mut history = SpeedHistory::default();
    assert!(history.sample([100.0, 0.0, 2.0, 0.0]));
    assert_eq!(history.samples(Series::DownloadSpeed).back(), Some(&100.0));
    assert_eq!(history.samples(Series::ActiveDownloads).back(), Some(&2.0));
    assert_eq!(history.samples(Series::DownloadSpeed).len(), LENGTH);
    // Idle again: the line goes on at 0 until the last sample above 0 has left.
    for _ in 0..LENGTH - 1 {
        assert!(history.sample([0.0; 4]));
    }
    assert!(history.sample([0.0; 4]));
    assert!(!history.sample([0.0; 4]));
}

#[test]
fn the_line_runs_from_the_bottom_to_the_peak() {
    let mut history = SpeedHistory::default();
    history.sample([50.0, 0.0, 0.0, 0.0]);
    let line = history.line(Series::DownloadSpeed);
    assert!(line.starts_with("M 0.0 995.0 "));
    assert!(line.ends_with("L 1000.0 5.0 "));
    assert!(history.area(Series::DownloadSpeed).ends_with("L 1000 1000 L 0 1000 Z"));
    assert_eq!(history.peak(Series::DownloadSpeed), 50.0);
}
