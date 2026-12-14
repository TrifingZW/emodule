//! 数值字段的实存值、类型边界与定长记录访问器。

/// 从同一存储字段取得的实值和可表示范围。
pub(super) struct Number {
    pub(super) value: i32,
    min: i32,
    max: i32,
}

impl Number {
    /// 将新输入限制在字段类型范围内。
    pub(super) fn clamp(&self, input: i32) -> i32 {
        input.clamp(self.min, self.max)
    }

    /// 回放值必须能原样写入。
    pub(super) fn accepts(&self, value: i32) -> bool {
        (self.min..=self.max).contains(&value)
    }
}

/// 由存储类型推导边界，不在字段表中另列类型。
macro_rules! numbers {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for Number {
                fn from(value: $ty) -> Self {
                    Self {
                        value: value.into(),
                        min: <$ty>::MIN.into(),
                        max: <$ty>::MAX.into(),
                    }
                }
            }
        )+
    };
}

numbers!(i8, u8, i16, u16, i32);

/// 直接赋值仅在输入越界时钳制；已预检的实值直接转换。
pub(super) fn store<T>(slot: &mut T, value: i32) -> Option<()>
where
    T: Copy + Into<Number> + TryFrom<i32>,
{
    *slot = T::try_from(value).or_else(|_| T::try_from((*slot).into().clamp(value))).ok()?;
    Some(())
}

/// 按原向量下标访问同一字段，不改变记录布局。
pub(super) struct Field<T> {
    pub(super) read: fn(&T, usize) -> Option<Number>,
    pub(super) write: fn(&mut T, usize, i32) -> Option<()>,
}

/// 从向量元素或其成员生成成对的读写访问器。
macro_rules! field {
    ($list:ident $(.$member:ident)?) => {
        $crate::wc4::numeric::Field {
            read: |data, index| {
                let item = data.$list.get(index)?;
                Some($crate::wc4::numeric::Number::from((*item)$(.$member)?))
            },
            write: |data, index, value| {
                let item = data.$list.get_mut(index)?;
                $crate::wc4::numeric::store(&mut (*item)$(.$member)?, value)
            },
        }
    };
}

pub(super) use field;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_saturates_but_replay_requires_an_exact_value() {
        for (field, min, max) in [
            (Number::from(0_i8), -128, 127),
            (Number::from(0_u8), 0, 255),
            (Number::from(0_i16), -32_768, 32_767),
            (Number::from(0_u16), 0, 65_535),
            (Number::from(0_i32), i32::MIN, i32::MAX),
        ] {
            assert_eq!(field.clamp(i32::MIN), min);
            assert_eq!(field.clamp(i32::MAX), max);
            assert!(field.accepts(min));
            assert!(field.accepts(max));
            if let Some(below) = min.checked_sub(1) {
                assert!(!field.accepts(below));
            }
            if let Some(above) = max.checked_add(1) {
                assert!(!field.accepts(above));
            }
        }
    }
}
