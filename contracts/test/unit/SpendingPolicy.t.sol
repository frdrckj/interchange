// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {SpendingPolicy} from "../../src/SpendingPolicy.sol";

contract SpendingPolicyTest is Test {
    SpendingPolicy internal policy;
    address internal owner = makeAddr("owner");
    address internal stranger = makeAddr("stranger");

    function setUp() public {
        policy = new SpendingPolicy(owner);
    }

    function test_anUnlistedMccHasNoTolerance() public view {
        assertEq(policy.toleranceBps(5999), 0);
        assertEq(policy.toleranceBps(0), 0);
    }

    function test_ownerSetsTolerance() public {
        vm.prank(owner);
        policy.setTolerance(5812, 2000);
        assertEq(policy.toleranceBps(5812), 2000);
    }

    function test_toleranceCanBeSetBackToZeroExplicitly() public {
        vm.startPrank(owner);
        policy.setTolerance(5812, 2000);
        policy.setTolerance(5812, 0);
        vm.stopPrank();
        assertEq(policy.toleranceBps(5812), 0);
    }

    function test_strangersCannotSetTolerance() public {
        vm.prank(stranger);
        vm.expectRevert(SpendingPolicy.NotOwner.selector);
        policy.setTolerance(5812, 2000);
    }

    function test_theCeilingCannotBeRaisedByTheOwner() public {
        // The point of the ceiling: a compromised policy owner still cannot let
        // a merchant clear an arbitrary multiple of the authorized amount.
        vm.prank(owner);
        vm.expectRevert(
            abi.encodeWithSelector(SpendingPolicy.ToleranceTooHigh.selector, uint16(10_001))
        );
        policy.setTolerance(5812, 10_001);
    }

    function test_exactlyTheCeilingIsAllowed() public {
        // Read the constant first: it is a call, and it would otherwise consume
        // the prank before setTolerance ever runs.
        uint16 ceiling = policy.MAX_TOLERANCE_BPS();
        vm.prank(owner);
        policy.setTolerance(5541, ceiling);
        assertEq(policy.toleranceBps(5541), 10_000);
    }

    function testFuzz_toleranceIsNeverAboveTheCeiling(uint16 mcc, uint16 bps) public {
        uint16 ceiling = policy.MAX_TOLERANCE_BPS();
        if (bps > ceiling) {
            vm.prank(owner);
            vm.expectRevert();
            policy.setTolerance(mcc, bps);
        } else {
            vm.prank(owner);
            policy.setTolerance(mcc, bps);
        }
        assertLe(policy.toleranceBps(mcc), ceiling);
    }

    function test_ownershipTransferMovesControl() public {
        vm.prank(owner);
        policy.transferOwnership(stranger);
        assertEq(policy.owner(), stranger);

        vm.prank(owner);
        vm.expectRevert(SpendingPolicy.NotOwner.selector);
        policy.setTolerance(5812, 1);
    }

    function test_cannotHandOwnershipToNobody() public {
        vm.prank(owner);
        vm.expectRevert(SpendingPolicy.ZeroAddress.selector);
        policy.transferOwnership(address(0));
    }
}
