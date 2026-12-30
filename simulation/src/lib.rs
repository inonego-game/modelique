/* BLOCK_HEADER_BEGIN =======================================================================
파일명 : lib.rs
수정일 : 2026-12-30

# 설명
Entry of the simulation part. Holds no solver yet.

# 특이사항, 제약사항
Clothes and trims call this part and never a solver directly, so that a solver can be exchanged.
========================================================================= BLOCK_HEADER_END */

//! Lets shapeless things settle. A flat shape, a starting shape, what holds it and what it meets go in; the settled
//! shape comes out, with the number of places where it passes through itself.
