//! Applying the configuration, one step at a time.
//!
//! A step first looks at what is in place. It changes the machine only when
//! something differs, then looks again: a step that ran is a step that took.
//! Running everything twice changes nothing the second time.

use crate::machine::Machine;

pub trait Step {
    /// What the step puts in place, as a person would name it.
    fn name(&self) -> String;

    /// Why the step has something to do, or `None` when everything it is
    /// responsible for is already in place. Looking changes nothing.
    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String>;

    /// Puts in place what is missing or different.
    fn apply(&self, machine: &dyn Machine) -> Result<(), String>;
}

/// What applying the steps did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// The steps that changed the machine.
    pub done: usize,
    /// The steps that found everything in place.
    pub in_place: usize,
}

/// Runs the steps in order, saying what each one does through `say`, and
/// stops at the first that fails.
pub fn run(
    machine: &dyn Machine,
    steps: &[Box<dyn Step>],
    say: &mut dyn FnMut(&str),
) -> Result<Summary, String> {
    let mut summary = Summary::default();
    for step in steps {
        let name = step.name();
        let failed = |reason: String| format!("{name}: {reason}");
        match step.pending(machine).map_err(failed)? {
            None => {
                say(&format!("  in place  {name}"));
                summary.in_place += 1;
            }
            Some(why) => {
                say(&format!("  to do     {name} ({why})"));
                step.apply(machine).map_err(failed)?;
                if let Some(still) = step.pending(machine).map_err(failed)? {
                    return Err(failed(format!("applied, and yet: {still}")));
                }
                say(&format!("  done      {name}"));
                summary.done += 1;
            }
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::machine::fake::FakeMachine;

    /// A step that is done once applied, unless told otherwise.
    struct Flag {
        name: &'static str,
        set: Cell<bool>,
        takes: bool,
        fails: bool,
    }

    impl Flag {
        fn new(name: &'static str) -> Self {
            Self {
                name,
                set: Cell::new(false),
                takes: true,
                fails: false,
            }
        }
    }

    impl Step for Flag {
        fn name(&self) -> String {
            self.name.to_owned()
        }

        fn pending(&self, _: &dyn Machine) -> Result<Option<String>, String> {
            Ok((!self.set.get()).then(|| "not set".to_owned()))
        }

        fn apply(&self, _: &dyn Machine) -> Result<(), String> {
            if self.fails {
                return Err("it broke".to_owned());
            }
            self.set.set(self.takes);
            Ok(())
        }
    }

    fn run_all(steps: &[Box<dyn Step>]) -> (Result<Summary, String>, Vec<String>) {
        let mut said = Vec::new();
        let result = run(&FakeMachine::default(), steps, &mut |line| {
            said.push(line.to_owned());
        });
        (result, said)
    }

    #[test]
    fn the_second_run_changes_nothing() {
        let steps: Vec<Box<dyn Step>> =
            vec![Box::new(Flag::new("one")), Box::new(Flag::new("two"))];
        let (first, said) = run_all(&steps);
        assert_eq!(
            first,
            Ok(Summary {
                done: 2,
                in_place: 0
            })
        );
        assert_eq!(
            said,
            [
                "  to do     one (not set)",
                "  done      one",
                "  to do     two (not set)",
                "  done      two"
            ]
        );
        let (second, said) = run_all(&steps);
        assert_eq!(
            second,
            Ok(Summary {
                done: 0,
                in_place: 2
            })
        );
        assert_eq!(said, ["  in place  one", "  in place  two"]);
    }

    #[test]
    fn a_failure_stops_before_the_next_step() {
        let mut broken = Flag::new("one");
        broken.fails = true;
        let steps: Vec<Box<dyn Step>> = vec![Box::new(broken), Box::new(Flag::new("two"))];
        let (result, said) = run_all(&steps);
        assert_eq!(result, Err("one: it broke".to_owned()));
        assert_eq!(said, ["  to do     one (not set)"]);
    }

    #[test]
    fn a_step_that_did_not_take_is_a_failure() {
        let mut idle = Flag::new("one");
        idle.takes = false;
        let steps: Vec<Box<dyn Step>> = vec![Box::new(idle)];
        let (result, _) = run_all(&steps);
        assert_eq!(result, Err("one: applied, and yet: not set".to_owned()));
    }
}
