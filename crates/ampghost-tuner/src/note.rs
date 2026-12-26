const REFERENCE_FREQUENCY: f64 = 440.0;
const SEMITONES: f64 = 12.0;
const CENTS_PER_SEMITONE: f64 = 100.0;
const NOTE_KEPT_WITHIN_CENTS: f64 = 60.0;

const NAMES_ABOVE_A: [(f64, NoteName); 12] = [
    (
        0.0,
        NoteName {
            flat: "A",
            sharp: "A",
        },
    ),
    (
        1.0,
        NoteName {
            flat: "Bb",
            sharp: "A#",
        },
    ),
    (
        2.0,
        NoteName {
            flat: "B",
            sharp: "B",
        },
    ),
    (
        3.0,
        NoteName {
            flat: "C",
            sharp: "C",
        },
    ),
    (
        4.0,
        NoteName {
            flat: "Db",
            sharp: "C#",
        },
    ),
    (
        5.0,
        NoteName {
            flat: "D",
            sharp: "D",
        },
    ),
    (
        6.0,
        NoteName {
            flat: "Eb",
            sharp: "D#",
        },
    ),
    (
        7.0,
        NoteName {
            flat: "E",
            sharp: "E",
        },
    ),
    (
        8.0,
        NoteName {
            flat: "F",
            sharp: "F",
        },
    ),
    (
        9.0,
        NoteName {
            flat: "Gb",
            sharp: "F#",
        },
    ),
    (
        10.0,
        NoteName {
            flat: "G",
            sharp: "G",
        },
    ),
    (
        11.0,
        NoteName {
            flat: "Ab",
            sharp: "G#",
        },
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteName {
    pub flat: &'static str,
    pub sharp: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    pub name: NoteName,
    pub below: NoteName,
    pub above: NoteName,
    pub cents: f64,
}

#[derive(Debug, Default)]
pub(crate) struct NoteFollower {
    kept: Option<f64>,
}

impl NoteFollower {
    pub(crate) fn follow(&mut self, frequency: Option<f64>) -> Option<Note> {
        let cents = frequency.map(|frequency| cents_between(REFERENCE_FREQUENCY, frequency));
        self.kept = cents.map(|cents| {
            self.kept
                .filter(|kept| cents_from(*kept, cents).abs() <= NOTE_KEPT_WITHIN_CENTS)
                .unwrap_or_else(|| (cents / CENTS_PER_SEMITONE).round())
        });
        let semitone = self.kept?;
        Some(Note {
            name: name_of(semitone),
            below: name_of(semitone - 1.0),
            above: name_of(semitone + 1.0),
            cents: cents_from(semitone, cents?),
        })
    }
}

fn cents_from(semitone: f64, cents: f64) -> f64 {
    cents - semitone * CENTS_PER_SEMITONE
}

fn name_of(semitone: f64) -> NoteName {
    let above_a = semitone.rem_euclid(SEMITONES);
    NAMES_ABOVE_A
        .iter()
        .rev()
        .find(|(semitones, _)| *semitones <= above_a)
        .map_or(NAMES_ABOVE_A[0].1, |(_, name)| *name)
}

pub(crate) fn cents_between(from: f64, to: f64) -> f64 {
    SEMITONES * CENTS_PER_SEMITONE * (to / from).log2()
}
