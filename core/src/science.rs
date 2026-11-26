//! The evidence the rules rest on. One card is shown on each break screen;
//! the tray menu opens the full list.
//!
//! Every number was read from the paper it is attributed to. `checked` says
//! where: the PubMed abstract, or the full text.

pub struct Card {
    /// The finding, one sentence.
    pub claim: &'static str,
    /// The numbers.
    pub detail: &'static str,
    /// Citation, design, known weakness.
    pub source: &'static str,
    /// Where the numbers were read.
    pub checked: &'static str,
}

const ABSTRACT: &str = "PubMed abstract";
const FULL_TEXT: &str = "full text";
const BOTH: &str = "finding in the PubMed abstract, numbers in the full text";

/// What to do during the break. Rest beat every substitute task (cards 2, 14);
/// walking is the only activity with a physiological marker behind it (card 3).
pub const PROTOCOL: &str = "Leave the chair. Walk. No task.";

/// Shown once the day's screen time passes the load line (card 6).
pub const LOAD_NOTE: &str = "choices drift to the easy and immediate. Park big decisions.";

pub const CARDS: &[Card] = &[
    Card {
        claim: "Feeling fine is not a measurement. That is why the clock decides.",
        detail: "After 20 min of sustained attention, slowing ranged from \u{2212}0.2\u{a0}% to +30.7\u{a0}% and did not follow rated fatigue (r\u{a0}=\u{a0}0.06). n\u{a0}=\u{a0}15.",
        source: "Lim et al. 2010, NeuroImage. Lab study, arterial spin labelling.",
        checked: FULL_TEXT,
    },
    Card {
        claim: "Rest restores attention. Switching to another task does not.",
        detail: "498 people: a brief task switch left the decline in vigilance unchanged. Recovery was best after complete rest, worst after carrying on.",
        source: "Helton & Russell 2012, Exp Brain Res; 2015, Cognition. Randomised experiments.",
        checked: ABSTRACT,
    },
    Card {
        claim: "Four hours in the chair slows blood flow in the middle cerebral artery.",
        detail: "Velocity change: \u{2212}3.2\u{a0}cm/s seated without a break, +0.6\u{a0}cm/s with 2 min of walking every 30 min (P\u{a0}=\u{a0}.02). n\u{a0}=\u{a0}15.",
        source: "Carter et al. 2018, J Appl Physiol. Crossover trial. No effect at age 78 (n\u{a0}=\u{a0}22).",
        checked: ABSTRACT,
    },
    Card {
        claim: "A break of 10 minutes or less changes how you feel more than how you perform.",
        detail: "Fatigue d\u{a0}=\u{a0}0.35, vigor d\u{a0}=\u{a0}0.36, performance d\u{a0}=\u{a0}0.16 (not significant). The longer the break, the larger the gain.",
        source: "Albulescu et al. 2022, PLoS One. Meta-analysis, 22 samples, N\u{a0}=\u{a0}2335.",
        checked: ABSTRACT,
    },
    Card {
        claim: "A 20 to 30 minute break buys back about two hours of decline.",
        detail: "School tests: \u{2212}0.9\u{a0}% of a standard deviation per hour of the day, +1.7\u{a0}% after a 20\u{2013}30 min break.",
        source: "Sievertsen et al. 2016, PNAS. Two million tests, children 8\u{2013}15, observational.",
        checked: BOTH,
    },
    Card {
        claim: "After hours of hard control work, choices turn impulsive while accuracy holds.",
        detail: "Six hours of working-memory and switching tasks: impulsive choices rose from hour 4.5, accuracy stayed near 95\u{a0}%. Easy work and leisure: no change. n\u{a0}=\u{a0}52.",
        source: "Blain et al. 2016, PNAS. Lab study with fMRI. One lab, one-tailed P\u{a0}=\u{a0}.039.",
        checked: BOTH,
    },
    Card {
        claim: "After a hard day, prefrontal glutamate is higher than after an easy one.",
        detail: "6.25 h of hard tasks against easy ones: higher lateral prefrontal glutamate by evening (p\u{a0}=\u{a0}.03) and higher glutamate/glutamine diffusion (p\u{a0}=\u{a0}.02); none in visual cortex. 24 against 16 people.",
        source: "Wiehler et al. 2022, Curr Biol. One study, unreplicated; the mechanism is disputed.",
        checked: BOTH,
    },
    Card {
        claim: "Twenty minutes of sustained attention leaves frontal blood flow lower.",
        detail: "After a 20-min reaction-time task: right middle frontal gyrus \u{2212}5.4\u{a0}% (p\u{a0}=\u{a0}.008) in the 4 min that followed. n\u{a0}=\u{a0}15.",
        source: "Lim et al. 2010, NeuroImage. Arterial spin labelling; no rest-only control.",
        checked: BOTH,
    },
    Card {
        claim: "Forty-five minutes of self-control puts sleep-like waves in the frontal cortex.",
        detail: "EEG delta activity rose over frontal areas after 45 min of control tasks. Rated fatigue and sleepiness did not differ. n\u{a0}=\u{a0}44.",
        source: "Ordali et al. 2024, PNAS. Lab study, not yet replicated.",
        checked: BOTH,
    },
    Card {
        claim: "Mental fatigue raises the slow EEG rhythms.",
        detail: "Across 21 studies, fatiguing tasks raised theta power (g\u{a0}=\u{a0}1.03) and alpha power (g\u{a0}=\u{a0}0.85).",
        source: "Tran et al. 2020, Psychophysiology. Meta-analysis.",
        checked: ABSTRACT,
    },
    Card {
        claim: "The markers outlast the task. A break is not a reset.",
        detail: "After a 32-min dual task, theta and alpha power kept rising through 20 min of rest; rated fatigue fell but stayed above baseline. n\u{a0}=\u{a0}15.",
        source: "Jacquet et al. 2021, Front Psychol. Small study, no control group.",
        checked: ABSTRACT,
    },
    Card {
        claim: "Mental fatigue is not an empty tank.",
        detail: "The brain takes about 20\u{a0}% of resting oxygen at 2\u{a0}% of body weight. A hard task shifts local blood flow by 5\u{a0}% or less and whole-brain oxygen use not at all.",
        source: "Raichle & Gusnard 2002, PNAS; Sokoloff et al. 1955, J Clin Invest (n\u{a0}=\u{a0}13).",
        checked: FULL_TEXT,
    },
    Card {
        claim: "Willpower does not drain in minutes.",
        detail: "Three preregistered multi-lab tests of \u{201c}ego depletion\u{201d}, 7,447 people: d\u{a0}=\u{a0}0.04, 0.06 and 0.10.",
        source: "Hagger 2016, Perspect Psychol Sci; Vohs 2021, Psychol Sci; Dang 2021, SPPS.",
        checked: ABSTRACT,
    },
    Card {
        claim: "Risk doubles inside two hours of unbroken work.",
        detail: "Injury risk in the last half-hour of a 2-h stretch was 2.08 times that of the first half-hour (95\u{a0}% CI 1.73\u{2013}2.43).",
        source: "Tucker et al. 2003, Lancet. Observational, shift workers; a 2006 follow-up found a flatter curve.",
        checked: ABSTRACT,
    },
    Card {
        claim: "Movement breaks give small gains in executive function and memory.",
        detail: "Interrupting sitting: executive function g\u{a0}=\u{a0}0.18 and 0.13, memory g\u{a0}=\u{a0}0.37, attention unchanged. 21 and 22 trials.",
        source: "Zhuang 2026; Huang 2026, Int J Behav Nutr Phys Act. Meta-analyses, low certainty.",
        checked: ABSTRACT,
    },
    Card {
        claim: "Five more minutes of rest each hour costs no output.",
        detail: "Data-entry staff with an added 5-min break per hour: less eyestrain and discomfort, speed held or higher. n\u{a0}=\u{a0}42 and 51.",
        source: "Galinsky et al. 2000, Ergonomics; 2007, Am J Ind Med. Field trials.",
        checked: ABSTRACT,
    },
    Card {
        claim: "A fixed break schedule: less fatigue in one trial, no difference in the next.",
        detail: "Self-timed breaks gave longer sessions, more fatigue and equal output (n\u{a0}=\u{a0}87). A second trial found no difference (n\u{a0}=\u{a0}94).",
        source: "Biwer et al. 2023, Br J Educ Psychol; Smits et al. 2025, Behav Sci.",
        checked: ABSTRACT,
    },
    Card {
        claim: "No block length is proven. Not 25, not 52, not 90.",
        detail: "60 people tested every 10 min for 9 h: no 90-min rhythm. The 52/17 figure comes from a vendor blog. No trial compares 25 min with another length.",
        source: "Neubauer & Freudenthaler 1995, Biol Psychol; Ogut 2025, BMC Med Educ (review).",
        checked: BOTH,
    },
    Card {
        claim: "A phone break restores less than other breaks.",
        detail: "Anagrams solved after the break: phone 6.38, other breaks 8.13, no break 5.32. n\u{a0}=\u{a0}414.",
        source: "Kang & Kurtzberg 2019, J Behav Addict. One experiment, students.",
        checked: BOTH,
    },
    Card {
        claim: "Six minutes of exercise lifts vigor more than sitting out the break.",
        detail: "Vigor d\u{a0}=\u{a0}0.84 right after and 0.64 twenty minutes later; an unstructured break 0.31\u{2013}0.34. n\u{a0}=\u{a0}66.",
        source: "Blasche et al. 2018, Stress Health. Within-subject, self-report.",
        checked: BOTH,
    },
];

pub fn card(index: usize) -> &'static Card {
    &CARDS[index % CARDS.len()]
}

/// Plain-text list of every card, for the "Evidence behind the rules" menu item.
pub fn report() -> String {
    let mut text = String::from(
        "Screen Blocker: evidence behind the rules\r\n\
         \r\n\
         What the evidence does not give: a proven block length, a proven work-to-rest\r\n\
         ratio, a tested daily limit, or any trial in programmers or in adults with\r\n\
         attention-deficit traits. The defaults are conventions inside these bounds.\r\n\
         \r\n",
    );
    for (i, card) in CARDS.iter().enumerate() {
        let plain = |s: &str| s.replace('\u{a0}', " ");
        text.push_str(&format!(
            "{}. {}\r\n   {}\r\n   {}\r\n   Numbers read in: {}.\r\n\r\n",
            i + 1,
            plain(card.claim),
            plain(card.detail),
            plain(card.source),
            card.checked
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_card_is_complete_and_fits_the_break_screen() {
        assert!(CARDS.len() >= 12);
        for card in CARDS {
            assert!(!card.claim.is_empty() && !card.detail.is_empty() && !card.source.is_empty());
            assert!(card.claim.chars().count() <= 90, "claim too long: {}", card.claim);
            assert!(card.detail.chars().count() <= 200, "detail too long: {}", card.detail);
            assert!(card.source.chars().count() <= 100, "source too long: {}", card.source);
            assert!(card.claim.ends_with('.'), "claim needs a full stop: {}", card.claim);
        }
    }

    #[test]
    fn cards_avoid_wording_the_evidence_does_not_support() {
        for card in CARDS {
            let text = format!("{} {}", card.claim, card.detail).to_lowercase();
            for banned in ["recharge", "refuel", "battery", "toxin", "willpower is", "optimal", "proven to"] {
                assert!(!text.contains(banned), "\"{banned}\" in: {}", card.claim);
            }
        }
        assert!(PROTOCOL.chars().count() <= 60);
    }

    #[test]
    fn the_report_lists_every_card_with_where_it_was_checked() {
        let report = report();
        assert_eq!(report.matches("Numbers read in:").count(), CARDS.len());
        assert!(!report.contains('\u{a0}'));
    }

    #[test]
    fn cards_rotate() {
        assert!(std::ptr::eq(card(0), card(CARDS.len())));
        assert!(!std::ptr::eq(card(0), card(1)));
    }
}
