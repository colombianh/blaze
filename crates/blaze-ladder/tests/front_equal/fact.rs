//! A fixture that expects a settled front-end answer must not accept a pending head as absence.

#[track_caller]
pub(super) fn settled<T>(answer: blaze_build::Answer<T, blaze_build::HeadNeed>) -> Option<T> {
    blaze_build::fact_or_error(answer).expect("fixture needs an unmade front-end head")
}
