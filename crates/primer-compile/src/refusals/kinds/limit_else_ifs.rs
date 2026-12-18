#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 221;
pub(crate) const READER: bool = true;

/// PROPOSED: an `else if` past [`crate::limits::MAX_ELSE_IFS`] in one
/// chain, with those of the chains it sits in.
pub const LIMIT_ELSE_IFS: Kind = Kind {
    id: "limit.else_ifs",
    unit: Unit::Place,
    rule: "One chain holds at most 64 `else if` lines, counting those of the chains it sits in.",
    fix: "Shorten the chain: test a range first, `if count < 33`, and choose within it by a chain of its own.",
    wrong: wrong(main!("\
event client started()

component App
  state count = 0
  state label = 0
  on started
    leave
  action leave
    exit
  action choose
    if count == 0
      label = 0
    else if count == 1
      label = 1
    else if count == 2
      label = 2
    else if count == 3
      label = 3
    else if count == 4
      label = 4
    else if count == 5
      label = 5
    else if count == 6
      label = 6
    else if count == 7
      label = 7
    else if count == 8
      label = 8
    else if count == 9
      label = 9
    else if count == 10
      label = 10
    else if count == 11
      label = 11
    else if count == 12
      label = 12
    else if count == 13
      label = 13
    else if count == 14
      label = 14
    else if count == 15
      label = 15
    else if count == 16
      label = 16
    else if count == 17
      label = 17
    else if count == 18
      label = 18
    else if count == 19
      label = 19
    else if count == 20
      label = 20
    else if count == 21
      label = 21
    else if count == 22
      label = 22
    else if count == 23
      label = 23
    else if count == 24
      label = 24
    else if count == 25
      label = 25
    else if count == 26
      label = 26
    else if count == 27
      label = 27
    else if count == 28
      label = 28
    else if count == 29
      label = 29
    else if count == 30
      label = 30
    else if count == 31
      label = 31
    else if count == 32
      label = 32
    else if count == 33
      label = 33
    else if count == 34
      label = 34
    else if count == 35
      label = 35
    else if count == 36
      label = 36
    else if count == 37
      label = 37
    else if count == 38
      label = 38
    else if count == 39
      label = 39
    else if count == 40
      label = 40
    else if count == 41
      label = 41
    else if count == 42
      label = 42
    else if count == 43
      label = 43
    else if count == 44
      label = 44
    else if count == 45
      label = 45
    else if count == 46
      label = 46
    else if count == 47
      label = 47
    else if count == 48
      label = 48
    else if count == 49
      label = 49
    else if count == 50
      label = 50
    else if count == 51
      label = 51
    else if count == 52
      label = 52
    else if count == 53
      label = 53
    else if count == 54
      label = 54
    else if count == 55
      label = 55
    else if count == 56
      label = 56
    else if count == 57
      label = 57
    else if count == 58
      label = 58
    else if count == 59
      label = 59
    else if count == 60
      label = 60
    else if count == 61
      label = 61
    else if count == 62
      label = 62
    else if count == 63
      label = 63
    else if count == 64
      label = 64
    else if count == 65
      label = 65
"), "else if count == 65", 0, Stage::Checking),
    right: main!("\
event client started()

component App
  state count = 0
  state label = 0
  on started
    leave
  action leave
    exit
  action choose
    if count < 33
      if count == 0
        label = 0
      else if count == 1
        label = 1
      else if count == 2
        label = 2
      else if count == 3
        label = 3
      else if count == 4
        label = 4
      else if count == 5
        label = 5
      else if count == 6
        label = 6
      else if count == 7
        label = 7
      else if count == 8
        label = 8
      else if count == 9
        label = 9
      else if count == 10
        label = 10
      else if count == 11
        label = 11
      else if count == 12
        label = 12
      else if count == 13
        label = 13
      else if count == 14
        label = 14
      else if count == 15
        label = 15
      else if count == 16
        label = 16
      else if count == 17
        label = 17
      else if count == 18
        label = 18
      else if count == 19
        label = 19
      else if count == 20
        label = 20
      else if count == 21
        label = 21
      else if count == 22
        label = 22
      else if count == 23
        label = 23
      else if count == 24
        label = 24
      else if count == 25
        label = 25
      else if count == 26
        label = 26
      else if count == 27
        label = 27
      else if count == 28
        label = 28
      else if count == 29
        label = 29
      else if count == 30
        label = 30
      else if count == 31
        label = 31
      else if count == 32
        label = 32
    else if count == 33
      label = 33
    else if count == 34
      label = 34
    else if count == 35
      label = 35
    else if count == 36
      label = 36
    else if count == 37
      label = 37
    else if count == 38
      label = 38
    else if count == 39
      label = 39
    else if count == 40
      label = 40
    else if count == 41
      label = 41
    else if count == 42
      label = 42
    else if count == 43
      label = 43
    else if count == 44
      label = 44
    else if count == 45
      label = 45
    else if count == 46
      label = 46
    else if count == 47
      label = 47
    else if count == 48
      label = 48
    else if count == 49
      label = 49
    else if count == 50
      label = 50
    else if count == 51
      label = 51
    else if count == 52
      label = 52
    else if count == 53
      label = 53
    else if count == 54
      label = 54
    else if count == 55
      label = 55
    else if count == 56
      label = 56
    else if count == 57
      label = 57
    else if count == 58
      label = 58
    else if count == 59
      label = 59
    else if count == 60
      label = 60
    else if count == 61
      label = 61
    else if count == 62
      label = 62
    else if count == 63
      label = 63
    else if count == 64
      label = 64
    else if count == 65
      label = 65
"),
};
