use rust_decimal::{Decimal, prelude::ToPrimitive};

use super::Activity;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionActivityRecords {
    pub assignments: Vec<Activity>,
    pub expirations: Vec<Activity>,
    pub trades: Vec<Activity>,
}

impl OptionActivityRecords {
    #[must_use]
    pub fn from_activities(records: Vec<Activity>) -> Self {
        let mut grouped = Self::default();

        for record in records {
            // Long-option exercise (OPEXC) delivers the same shares and strike cash
            // as assignment of the opposite short, so it shares the assignment ledger.
            if record.is_option_assignment() || record.is_option_exercise() {
                grouped.assignments.push(record);
            } else if record.is_option_expiration() {
                grouped.expirations.push(record);
            } else if record.is_option_trade() {
                grouped.trades.push(record);
            }
        }

        grouped
    }
}

impl Activity {
    #[must_use]
    pub fn date(&self) -> Option<&str> {
        self.date.as_deref()
    }

    #[must_use]
    pub fn occurred_at(&self) -> Option<&str> {
        self.date().or_else(|| self.sort_timestamp())
    }

    #[must_use]
    pub fn created_at(&self) -> Option<&str> {
        self.created_at.as_deref()
    }

    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    #[must_use]
    pub fn activity_sub_type(&self) -> Option<&str> {
        self.activity_sub_type.as_deref()
    }

    #[must_use]
    pub fn net_amount(&self) -> Option<Decimal> {
        self.net_amount
    }

    #[must_use]
    pub fn per_share_amount(&self) -> Option<Decimal> {
        self.per_share_amount
    }

    #[must_use]
    pub fn execution_id(&self) -> Option<&str> {
        self.execution_id.as_deref()
    }

    #[must_use]
    pub fn sort_timestamp(&self) -> Option<&str> {
        self.transaction_time
            .as_deref()
            .or_else(|| self.created_at())
    }

    #[must_use]
    pub fn qty_i32(&self) -> Option<i32> {
        self.qty.and_then(|value| value.trunc().to_i32())
    }

    #[must_use]
    pub fn is_option_assignment(&self) -> bool {
        self.activity_type == "OPASN"
    }

    /// Long-option exercise. Brokers emit OPEXC instead of OPASN when the holder exercises.
    #[must_use]
    pub fn is_option_exercise(&self) -> bool {
        self.activity_type == "OPEXC"
    }

    #[must_use]
    pub fn is_option_expiration(&self) -> bool {
        self.activity_type == "OPEXP"
    }

    #[must_use]
    pub fn is_option_trade(&self) -> bool {
        self.activity_type == "OPTRD"
    }
}

#[cfg(test)]
mod tests {
    use super::{Activity, OptionActivityRecords};

    #[test]
    fn exercise_is_grouped_with_assignments() {
        let grouped = OptionActivityRecords::from_activities(vec![
            Activity { id: "exercise".to_string(), activity_type: "OPEXC".to_string(), ..Activity::default() },
            Activity { id: "assign".to_string(), activity_type: "OPASN".to_string(), ..Activity::default() },
            Activity { id: "expire".to_string(), activity_type: "OPEXP".to_string(), ..Activity::default() },
            Activity { id: "trade".to_string(), activity_type: "OPTRD".to_string(), ..Activity::default() },
        ]);
        assert_eq!(grouped.assignments.len(), 2);
        assert!(grouped.assignments.iter().any(|record| record.is_option_exercise()));
        assert_eq!(grouped.expirations.len(), 1);
        assert_eq!(grouped.trades.len(), 1);
    }
}
