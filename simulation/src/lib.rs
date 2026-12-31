/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-30

# Description
Entry of the simulation part. Holds no solver yet.

# Notes and constraints
Clothes and trims call this part and never a solver directly, so that a solver can be exchanged.
========================================================================= BLOCK_HEADER_END */

//! Lets shapeless things settle. A flat shape, a starting shape, what holds it and what it meets go in; the settled
//! shape comes out, with the number of places where it passes through itself.
