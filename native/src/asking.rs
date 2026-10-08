//! Working through the questions an agent asked, one at a time.
//!
//! An agent asks through the companion's `ask_user_question` tool: up to a
//! few questions at once, each with choices, some allowing several. The
//! tool call is held until all of them are answered or the whole set is
//! declined. An answer is the labels chosen, or words of the user's own in
//! place of a choice.

use codeg_lib::acp::question::{QuestionAnswer, QuestionAnswerItem, QuestionSpec};

use crate::live::Question;

pub struct Asking {
    /// Of the whole set: what the answer is sent under.
    pub id: String,
    questions: Vec<QuestionSpec>,
    /// The question in front.
    at: usize,
    /// The labels given so far, by question.
    answers: Vec<Vec<String>>,
    /// What is picked of the question in front when it allows several, in
    /// the order it was picked.
    picked: Vec<String>,
}

impl Asking {
    pub fn new(question: &Question) -> Self {
        Self { id: question.id.clone(), questions: question.questions.clone(), at: 0, answers: Vec::new(), picked: Vec::new() }
    }

    /// The question in front.
    pub fn current(&self) -> Option<&QuestionSpec> {
        self.questions.get(self.at)
    }

    /// Which question is in front, counted from one, and how many there are.
    pub fn place(&self) -> (usize, usize) {
        (self.at + 1, self.questions.len())
    }

    pub fn is_last(&self) -> bool {
        self.at + 1 >= self.questions.len()
    }

    pub fn is_picked(&self, label: &str) -> bool {
        self.picked.iter().any(|picked| picked == label)
    }

    /// The question in front is answered with `labels`. Returns the whole
    /// answer when that was the last one.
    fn answered(&mut self, labels: Vec<String>) -> Option<QuestionAnswer> {
        self.current()?;
        self.answers.push(labels);
        self.picked.clear();
        self.at += 1;
        (self.at >= self.questions.len()).then(|| QuestionAnswer {
            answers: self
                .questions
                .iter()
                .zip(&self.answers)
                .map(|(question, labels)| QuestionAnswerItem { question_id: question.id.clone(), labels: labels.clone() })
                .collect(),
            declined: false,
        })
    }

    /// A choice was clicked. On a question with one answer that answers it;
    /// on one that allows several it is picked, or put back.
    pub fn pick(&mut self, label: &str) -> Option<QuestionAnswer> {
        let question = self.current()?;
        if !question.multi_select {
            return self.answered(vec![label.to_string()]);
        }
        match self.picked.iter().position(|picked| picked == label) {
            Some(at) => {
                self.picked.remove(at);
            }
            None => self.picked.push(label.to_string()),
        }
        None
    }

    /// Done with a question that allows several: what is picked is the
    /// answer, in the order the question lists it. Nothing picked is an
    /// answer too.
    pub fn confirm(&mut self) -> Option<QuestionAnswer> {
        let question = self.current()?;
        let labels = question.options.iter().map(|option| option.label.clone()).filter(|label| self.is_picked(label)).collect();
        self.answered(labels)
    }

    /// The user's own words for the question in front, in place of a
    /// choice; on a question that allows several, along with what is picked.
    pub fn say(&mut self, text: &str) -> Option<QuestionAnswer> {
        let question = self.current()?;
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let mut labels: Vec<String> = match question.multi_select {
            true => question.options.iter().map(|option| option.label.clone()).filter(|label| self.is_picked(label)).collect(),
            false => Vec::new(),
        };
        labels.push(text.to_string());
        self.answered(labels)
    }

    /// The answer that declines the whole set: the agent goes on by its own
    /// judgment.
    pub fn declined() -> QuestionAnswer {
        QuestionAnswer { answers: Vec::new(), declined: true }
    }
}

#[cfg(test)]
mod tests {
    use super::Asking;
    use crate::live::Question;
    use codeg_lib::acp::question::{QuestionOption, QuestionSpec};

    fn question(id: &str, multi_select: bool, labels: &[&str]) -> QuestionSpec {
        QuestionSpec {
            id: id.into(),
            question: format!("{id}?"),
            header: id.into(),
            multi_select,
            options: labels.iter().map(|label| QuestionOption { label: label.to_string(), description: String::new() }).collect(),
            is_secret: false,
        }
    }

    fn set() -> Question {
        Question {
            id: "set-1".into(),
            questions: vec![question("how", false, &["小步改", "重写"]), question("what", true, &["测试", "文档", "示例"]), question("why", false, &["快", "稳"])],
        }
    }

    fn labels(answer: &codeg_lib::acp::question::QuestionAnswer) -> Vec<(String, Vec<String>)> {
        answer.answers.iter().map(|item| (item.question_id.clone(), item.labels.clone())).collect()
    }

    #[test]
    fn questions_are_answered_one_at_a_time_and_sent_together() {
        let mut asking = Asking::new(&set());
        assert_eq!((asking.place(), asking.is_last()), ((1, 3), false));

        // One answer: a click answers it and the next comes to the front.
        assert!(asking.pick("重写").is_none());
        assert_eq!(asking.place(), (2, 3));
        assert_eq!(asking.current().map(|question| question.id.as_str()), Some("what"));

        // Several: clicks pick and put back, and it is answered when done,
        // in the question's order whatever the order of the clicks.
        assert!(asking.pick("示例").is_none());
        assert!(asking.pick("测试").is_none());
        assert!(asking.pick("文档").is_none());
        assert!(asking.pick("文档").is_none());
        assert!(asking.is_picked("示例") && asking.is_picked("测试") && !asking.is_picked("文档"));
        assert_eq!(asking.place(), (2, 3), "picking does not move on");
        assert!(asking.confirm().is_none());
        assert!(asking.is_last() && !asking.is_picked("测试"), "what was picked belongs to the question it was picked for");

        let answer = asking.pick("稳").expect("the last answer completes the set");
        assert!(!answer.declined);
        assert_eq!(
            labels(&answer),
            [("how".to_string(), vec!["重写".to_string()]), ("what".into(), vec!["测试".into(), "示例".into()]), ("why".into(), vec!["稳".into()])]
        );
        // Nothing is in front any more, and nothing more can be answered.
        assert!(asking.current().is_none() && asking.pick("快").is_none() && asking.say("再说一句").is_none());
    }

    #[test]
    fn words_of_the_users_own_stand_in_for_a_choice() {
        let mut asking = Asking::new(&set());
        assert!(asking.say("   ").is_none());
        assert_eq!(asking.place(), (1, 3), "nothing said is no answer");
        assert!(asking.say(" 先别动，等我看完 ").is_none());
        // With several allowed, they go along with what is picked.
        asking.pick("文档");
        assert!(asking.say("还有变更记录").is_none());
        // Several allowed and nothing picked is an answer too.
        let mut other = Asking::new(&Question { id: "set-2".into(), questions: vec![question("only", true, &["甲", "乙"])] });
        assert_eq!(labels(&other.confirm().expect("the only question")), [("only".to_string(), Vec::<String>::new())]);

        let answer = asking.say("都行").expect("the last answer");
        assert_eq!(
            labels(&answer),
            [
                ("how".to_string(), vec!["先别动，等我看完".to_string()]),
                ("what".into(), vec!["文档".into(), "还有变更记录".into()]),
                ("why".into(), vec!["都行".into()]),
            ]
        );
        assert!(Asking::declined().declined && Asking::declined().answers.is_empty());
    }
}
