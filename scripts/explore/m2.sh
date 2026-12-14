#!/usr/bin/env bash
export EXPLORE_CLASS=id.or.oo.pr.engine.m2.M2Test
export EXPLORE_METHODS="busybox environment failures exposure python nginx distroless"
export EXPLORE_WORK=m2
exec "$(dirname "$0")/a1.sh" "$@"
