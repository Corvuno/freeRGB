//! Keeps Slint models stable across polls: a control that is being used must
//! not be recreated, so unchanged rows and lists are left alone.

use slint::{Model, ModelRc, SharedString, VecModel};

/// Updates `model` in place, or hands a new one to `set` when that is not
/// possible (another length or a foreign model type).
pub fn set_model<T: Clone + PartialEq + 'static>(
    model: &ModelRc<T>,
    next: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    let same_shape =
        model.row_count() == next.len() && (next.is_empty() || model.as_any().is::<VecModel<T>>());
    if !same_shape {
        set(ModelRc::new(VecModel::from(next)));
        return;
    }
    for (i, row) in next.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// The old list if it says the same, so the row holding it compares equal.
pub fn keep_list(old: Option<ModelRc<SharedString>>, next: Vec<String>) -> ModelRc<SharedString> {
    if let Some(old) = old {
        if old.iter().map(String::from).eq(next.iter().cloned()) {
            return old;
        }
    }
    strings(next)
}

pub fn strings(items: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

pub fn index_of(list: &[String], item: &str) -> i32 {
    list.iter().position(|x| x == item).map_or(-1, |i| i as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_updated_in_place_and_lists_are_reused() {
        let model = ModelRc::new(VecModel::from(vec![1, 2]));
        set_model(&model, vec![1, 3], |_| panic!("same length"));
        assert_eq!(model.row_data(1), Some(3));
        let mut replaced = false;
        set_model(&model, vec![1], |_| replaced = true);
        assert!(replaced);
        let list = strings(vec!["a".into()]);
        assert!(keep_list(Some(list.clone()), vec!["a".into()]) == list);
        assert!(keep_list(Some(list.clone()), vec!["b".into()]) != list);
    }
}
