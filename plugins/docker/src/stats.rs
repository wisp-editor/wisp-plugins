//! Reading streaming `docker stats --no-trunc --format json`, and the CPU
//! and memory history the tool draws from it.
//!
//! The CLI redraws a screen even when it prints JSON: each frame starts
//! with `ESC [H`, each line ends with `ESC [K`, an empty line follows the
//! last one, and `ESC [J` ends the frame. [`Frames`] cuts the byte stream
//! into frames on `ESC [J`, strips the codes and parses each line;
//! [`History`] keeps one sample a second (every second 500 ms frame), at
//! most [`SAMPLES`] per container.

use std::collections::HashMap;

use serde::Deserialize;

/// How many samples a container keeps: the last 60 s at one a second.
pub const SAMPLES: usize = 60;

const HOME: &[u8] = b"\x1b[H";
const CLEAR_LINE: &[u8] = b"\x1b[K";
const CLEAR_BELOW: &[u8] = b"\x1b[J";

/// One line of a frame: one container's numbers as the CLI prints them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Stat {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "Name", default)]
    pub name: String,
    /// Such as `0.54%`, past 100% on several cores, or `--`.
    #[serde(rename = "CPUPerc", default)]
    pub cpu: String,
    /// Such as `20.2MiB / 7.748GiB`.
    #[serde(rename = "MemUsage", default)]
    pub mem_usage: String,
    /// Such as `0.25%`.
    #[serde(rename = "MemPerc", default)]
    pub mem_perc: String,
}

/// Cuts the stream into frames.
#[derive(Default)]
pub struct Frames {
    buffer: Vec<u8>,
}

impl Frames {
    /// Takes the next bytes and returns the frames they finish, oldest
    /// first. A line that isn't JSON is left out.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<Stat>> {
        self.buffer.extend_from_slice(bytes);
        let mut frames = Vec::new();
        while let Some(end) = find(&self.buffer, CLEAR_BELOW) {
            let frame: Vec<u8> = self.buffer.drain(..end + CLEAR_BELOW.len()).collect();
            frames.push(parse_frame(&frame[..end]));
        }
        frames
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// A frame's lines without the cursor codes, parsed; empty lines skipped.
pub fn parse_frame(bytes: &[u8]) -> Vec<Stat> {
    let text = String::from_utf8_lossy(bytes)
        .replace(std::str::from_utf8(HOME).unwrap_or_default(), "")
        .replace(std::str::from_utf8(CLEAR_LINE).unwrap_or_default(), "");
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<Stat>(line).ok())
        .filter(|stat| !stat.id.is_empty())
        .collect()
}

/// A container's samples, oldest first, and its latest numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub cpu: Vec<f64>,
    pub memory: Vec<f64>,
    pub latest: Stat,
}

/// The last minute of samples per container, by full id.
#[derive(Default)]
pub struct History {
    frames: u64,
    series: HashMap<String, Series>,
}

impl History {
    /// Takes a frame. Every second frame becomes a sample (the first, the
    /// third and so on), so samples come once a second; a container the
    /// sample leaves out stopped, and its history goes. Returns whether
    /// the frame was kept.
    pub fn frame(&mut self, stats: Vec<Stat>) -> bool {
        self.frames += 1;
        if self.frames.is_multiple_of(2) {
            return false;
        }
        let mut next = HashMap::with_capacity(stats.len());
        for stat in stats {
            let mut series = self.series.remove(&stat.id).unwrap_or_default();
            push_capped(&mut series.cpu, percent(&stat.cpu).unwrap_or(0.0));
            push_capped(&mut series.memory, percent(&stat.mem_perc).unwrap_or(0.0));
            series.latest = stat;
            next.insert(series.latest.id.clone(), series);
        }
        self.series = next;
        true
    }

    pub fn get(&self, id: &str) -> Option<&Series> {
        self.series.get(id)
    }

    pub fn clear(&mut self) {
        self.frames = 0;
        self.series.clear();
    }
}

fn push_capped(values: &mut Vec<f64>, value: f64) {
    values.push(value);
    if values.len() > SAMPLES {
        let extra = values.len() - SAMPLES;
        values.drain(..extra);
    }
}

/// `0.54%` reads 0.54; `--` and anything else read nothing.
pub fn percent(text: &str) -> Option<f64> {
    let value: f64 = text.trim().strip_suffix('%')?.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// The top of a CPU sparkline: 100 (one core), or more when a sample
/// passed it on several cores.
pub fn cpu_max(values: &[f64]) -> f64 {
    values.iter().copied().fold(100.0, f64::max)
}

/// The Memory column's text from `MemUsage`: `20.2MiB / 7.748GiB` reads
/// `20.2 MiB`, `548KiB / 7.748GiB` reads `548 KiB`. `--` reads nothing.
pub fn memory_text(mem_usage: &str) -> String {
    let usage = mem_usage.split(" / ").next().unwrap_or("").trim();
    human_size(usage)
}

/// The memory limit from `MemUsage`, such as `7.748 GiB`.
pub fn memory_limit(mem_usage: &str) -> String {
    mem_usage
        .split(" / ")
        .nth(1)
        .map(|limit| human_size(limit.trim()))
        .unwrap_or_default()
}

/// `9.508MiB` reads `9.5 MiB`; values of 100 and more drop the decimal.
fn human_size(text: &str) -> String {
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let Ok(value) = number.parse::<f64>() else {
        return String::new();
    };
    let unit = unit.trim();
    match value >= 100.0 || value.fract() == 0.0 {
        true => format!("{value:.0} {unit}"),
        false => format!("{value:.1} {unit}"),
    }
    .trim_end()
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &[u8] = include_bytes!("../tests/data/stats-stream-5s.stdout");

    #[test]
    fn frames_from_the_recorded_stream() {
        let mut frames = Frames::default();
        // Fed in odd-sized chunks, as a pipe delivers them.
        let mut all = Vec::new();
        for chunk in STREAM.chunks(777) {
            all.extend(frames.push(chunk));
        }
        assert_eq!(all.len(), 7);
        assert_eq!(all[0].len(), 7);
        assert_eq!(all[0][4].name, "wisp-kit-cpu");
        assert_eq!(all[0][4].cpu, "98.79%");
        // wisp-kit-unhealthy was killed: gone from the fourth frame.
        assert!(all[2].iter().any(|stat| stat.name == "wisp-kit-unhealthy"));
        assert!(!all[3].iter().any(|stat| stat.name == "wisp-kit-unhealthy"));
        assert_eq!(all[6].len(), 6);
    }

    #[test]
    fn a_frame_waits_for_its_end() {
        let mut frames = Frames::default();
        let line = br#"{"ID":"a","CPUPerc":"1.00%","MemUsage":"1MiB / 2GiB","MemPerc":"0.05%"}"#;
        let mut start = b"\x1b[H".to_vec();
        start.extend_from_slice(line);
        start.extend_from_slice(b"\x1b[K\n\x1b[K\n");
        assert!(frames.push(&start).is_empty());
        let done = frames.push(b"\x1b[J\x1b[H");
        assert_eq!(done.len(), 1);
        assert_eq!(done[0][0].id, "a");
    }

    #[test]
    fn every_second_frame_is_a_sample_and_sixty_are_kept() {
        let mut history = History::default();
        let stat = |cpu: &str| Stat {
            id: "a".into(),
            cpu: cpu.into(),
            mem_perc: "1.00%".into(),
            ..Stat::default()
        };
        assert!(history.frame(vec![stat("1%")]));
        assert!(!history.frame(vec![stat("2%")]));
        assert!(history.frame(vec![stat("3%")]));
        assert_eq!(history.get("a").unwrap().cpu, vec![1.0, 3.0]);
        for n in 0..200 {
            history.frame(vec![stat(&format!("{n}%"))]);
        }
        let series = history.get("a").unwrap();
        assert_eq!(series.cpu.len(), SAMPLES);
        assert_eq!(series.cpu.last(), Some(&199.0));
        assert_eq!(series.cpu.first(), Some(&81.0));
        // A sample without the container drops it.
        history.frame(vec![]);
        history.frame(vec![]);
        assert!(history.get("a").is_none());
    }

    #[test]
    fn sizes_and_percents() {
        assert_eq!(memory_text("20.2MiB / 7.748GiB"), "20.2 MiB");
        assert_eq!(memory_text("9.508MiB / 7.748GiB"), "9.5 MiB");
        assert_eq!(memory_text("548KiB / 7.748GiB"), "548 KiB");
        assert_eq!(memory_text("0B / 0B"), "0 B");
        assert_eq!(memory_text("-- / --"), "");
        assert_eq!(memory_limit("548KiB / 7.748GiB"), "7.7 GiB");
        assert_eq!(percent("100.07%"), Some(100.07));
        assert_eq!(percent("--"), None);
        assert_eq!(cpu_max(&[1.0, 180.5]), 180.5);
        assert_eq!(cpu_max(&[1.0]), 100.0);
    }
}
