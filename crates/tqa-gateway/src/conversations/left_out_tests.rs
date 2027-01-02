//! GW-U-313: the parts after a point is chosen or a part is brought back, by themselves (ADR-0048).
use super::{inside, with_point, without};
use crate::GatewayError;
use tqa_types::LeftOutPart;

fn parts(pairs: &[(u64, u64)]) -> Vec<LeftOutPart> {
    pairs
        .iter()
        .map(|&(from, through)| LeftOutPart {
            from: from.into(),
            through: through.into(),
        })
        .collect()
}

// TEST: GW-U-313
#[test]
fn gw_u_313_a_point_takes_in_what_follows_and_joins_what_touches() -> Result<(), GatewayError> {
    // Whether a message that is in lies between the point and the part before it.
    let (apart, touching) = (true, false);
    for (why, before, from, between, after) in [
        ("the first choice", &[][..], 4, apart, &[(4, 20)][..]),
        ("a kept turn", &[(4, 6)], 10, apart, &[(4, 6), (10, 20)]),
        ("right behind a part", &[(4, 6)], 7, touching, &[(4, 20)]),
        ("behind its event", &[(4, 6)], 8, touching, &[(4, 20)]),
        (
            "only the last joins",
            &[(1, 3), (7, 9)],
            11,
            touching,
            &[(1, 3), (7, 20)],
        ),
        (
            "before two parts",
            &[(7, 9), (13, 15)],
            4,
            apart,
            &[(4, 20)],
        ),
        (
            "between two parts",
            &[(4, 6), (13, 15)],
            10,
            apart,
            &[(4, 6), (10, 20)],
        ),
        ("at a part's own start", &[(7, 9)], 7, apart, &[(7, 20)]),
    ] {
        assert_eq!(
            with_point(&parts(before), (from, between), 20)?,
            parts(after),
            "{why}"
        );
    }
    assert!(matches!(
        with_point(&parts(&[(4, 9)]), (7, touching), 20),
        Err(GatewayError::NotFound)
    ));
    assert!(!inside(&parts(&[(4, 9)]), 10)?);
    Ok(())
}

// TEST: GW-U-313
#[test]
fn gw_u_313_one_part_or_all_is_brought_back() -> Result<(), GatewayError> {
    let both = parts(&[(4, 6), (13, 15)]);
    assert_eq!(without(&both, Some(4))?, parts(&[(13, 15)]));
    assert_eq!(without(&both, None)?, parts(&[]));
    assert!(matches!(
        without(&both, Some(5)),
        Err(GatewayError::NotFound)
    ));
    Ok(())
}
