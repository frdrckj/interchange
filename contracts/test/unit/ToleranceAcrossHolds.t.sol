// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {BaseTest} from "../Base.t.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";

/// Regression for a bug the invariant suite found.
///
/// A capture above the authorized amount has to draw the excess from funds that
/// are genuinely free. Checking it against the account's whole balance is not
/// enough, because part of that balance can be reserved by a different hold. Get
/// this wrong and totalHeld ends up larger than balanceOf, at which point
/// availableBalance underflows and a sibling authorization is quietly funded out
/// of money that was promised to someone else.
contract ToleranceAcrossHoldsTest is BaseTest {
    bytes32 internal constant A = keccak256("hold-a");
    bytes32 internal constant B = keccak256("hold-b");

    function test_overToleranceCaptureCannotEatASiblingHoldsReservation() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(A, alice, 50 * ONE_DOLLAR, MCC_RESTAURANT); // ceiling 60
        _lock(B, alice, 50 * ONE_DOLLAR, MCC_PLAIN);

        assertEq(vault.totalHeld(alice), 100 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 0, "nothing is free");

        // 60 is inside A's tolerance, but the extra 10 would have to come out of
        // what B is holding. There is no free money, so it has to fail.
        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.InsufficientAvailable.selector, 60 * ONE_DOLLAR, 50 * ONE_DOLLAR
            )
        );
        vault.capture(A, 60 * ONE_DOLLAR);

        // And the books are untouched.
        assertEq(vault.totalHeld(alice), 100 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 100 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 0);
    }

    function test_theSameCaptureSucceedsOnceThereIsFreeMoney() public {
        _deposit(alice, 110 * ONE_DOLLAR);
        _lock(A, alice, 50 * ONE_DOLLAR, MCC_RESTAURANT);
        _lock(B, alice, 50 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.availableBalance(alice), 10 * ONE_DOLLAR);

        _capture(A, 60 * ONE_DOLLAR);

        assertEq(vault.balanceOf(alice), 50 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 50 * ONE_DOLLAR, "B is untouched");
        assertEq(vault.availableBalance(alice), 0);
        assertEq(token.balanceOf(recipient), 60 * ONE_DOLLAR);
    }

    function test_availableBalanceNeverUnderflows() public {
        // The shape the fuzzer shrank to: hold everything, then reach for the
        // tolerance band.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(A, alice, 50 * ONE_DOLLAR, MCC_FUEL); // ceiling 100
        _lock(B, alice, 50 * ONE_DOLLAR, MCC_FUEL);

        for (uint256 amount = 1; amount <= 100; amount += 7) {
            uint256 snap = vm.snapshotState();
            vm.prank(delegate);
            (bool ok,) = address(vault)
                .call(abi.encodeCall(SettlementVault.capture, (A, amount * ONE_DOLLAR)));
            if (ok) {
                // Whatever went through, the books still hold together.
                assertLe(
                    vault.totalHeld(alice), vault.balanceOf(alice), "totalHeld overtook balance"
                );
                assertEq(
                    vault.balanceOf(alice), vault.availableBalance(alice) + vault.totalHeld(alice)
                );
            }
            vm.revertToState(snap);
        }
    }
}
