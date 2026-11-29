//! 기준값 자료로 만든 문장과 알림을 모두 출력한다(눈으로 검토할 때 `-- --nocapture`로 돌린다).

mod common;

use common::{dies, options, pairs};
use pg_compare::compare;

#[test]
fn dump_sentences_and_notices() {
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    let mut n = 0;
    for g in &r.groups {
        for s in &g.sentences {
            println!("[{}] {} | {}", g.key.label(), s.code, s.text);
            n += 1;
        }
        for c in &g.conditions {
            for s in &c.sentences {
                println!(
                    "[{} {}] {} | {}",
                    g.key.label(),
                    c.condition,
                    s.code,
                    s.text
                );
                n += 1;
            }
        }
        for c in &g.comparisons {
            for s in &c.sentences {
                println!(
                    "[{} {} vs {}] {} | {}",
                    g.key.label(),
                    c.condition,
                    c.reference,
                    s.code,
                    s.text
                );
                n += 1;
            }
        }
    }
    for b in &r.bond {
        for s in &b.sentences {
            println!("[bond {}] {} | {}", b.case.label(), s.code, s.text);
        }
        for c in &b.conditions {
            for s in &c.sentences {
                println!("[bond {}] {} | {}", c.condition, s.code, s.text);
            }
        }
        for c in &b.comparisons {
            for s in &c.sentences {
                println!(
                    "[bond {} vs {}] {} | {}",
                    c.condition, c.reference, s.code, s.text
                );
            }
        }
    }
    for x in &r.notices {
        println!(
            "<{}:{}> {} {:?}",
            x.level.code(),
            x.code,
            x.message,
            x.image_ids
        );
    }
    assert!(n > 0);
}
