// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";

/// Proves the toolchain is wired up before Phase 3 puts real contracts here.
contract ScaffoldTest is Test {
    function test_forgeStdResolves() public pure {
        assertEq(uint256(1), uint256(1));
    }
}
