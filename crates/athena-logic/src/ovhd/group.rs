//! Named groups of like things (contacts, lamps), generic over what each
//! member holds: `Korries<bool>` is a reading, `Korries<Debouncer>` the
//! debouncers for it. Members are named fields, so a test or a board map
//! says `korries.hvac_off`, never an index.

macro_rules! group {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name<T> {
            $($(#[$field_meta])* pub $field: T,)+
        }

        impl<T> $name<T> {
            /// Every member set to `value`.
            pub fn splat(value: T) -> Self
            where
                T: Copy,
            {
                Self { $($field: value,)+ }
            }

            pub fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> $name<U> {
                $name { $($field: f(&self.$field),)+ }
            }

            /// Combine member by member with another group.
            pub fn zip<U, V>(&self, other: &$name<U>, mut f: impl FnMut(&T, &U) -> V) -> $name<V> {
                $name { $($field: f(&self.$field, &other.$field),)+ }
            }

            /// Update each member from the matching member of another group.
            pub fn zip_mut<U>(&mut self, other: &$name<U>, mut f: impl FnMut(&mut T, &U)) {
                $(f(&mut self.$field, &other.$field);)+
            }

            pub fn all(&self, mut f: impl FnMut(&T) -> bool) -> bool {
                true $(&& f(&self.$field))+
            }
        }
    };
}

pub(crate) use group;
