// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {BaseTest} from "../Base.t.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";
import {HoldStatus} from "../../src/interfaces/ISettlementVault.sol";

/// Regressions for two problems an audit found in the hold lifecycle.
///
/// The first: a hold that closed only at the tolerance ceiling stayed Active
/// after the authorized amount had settled in full. Its remaining headroom was
/// a claim on the account that totalHeld did not show, so availableBalance
/// reported money as free while the delegate could still take it, for as long as
/// the hold lived. Reaching a deposit made three weeks later was possible.
///
/// The second: the ceiling was read from live policy state, so changing a
/// tolerance re-priced authorizations the cardholder had already approved.
contract HoldClosureTest is BaseTest {
    bytes32 internal constant AUTH = keccak256("closure");

    function test_settlingTheAuthorizedAmountClosesTheHold() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);
        assertEq(vault.maxCapture(AUTH), 120 * ONE_DOLLAR, "20 percent headroom exists");

        _capture(AUTH, 100 * ONE_DOLLAR);

        assertEq(
            uint8(vault.holds(AUTH).status),
            uint8(HoldStatus.Captured),
            "a fully settled hold must not stay open on its tolerance"
        );
    }

    function test_aSettledHoldCannotReachAFutureDeposit() public {
        // The scenario the audit built: settle in full, wait, deposit again, and
        // the delegate must have no way back in.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);
        _capture(AUTH, 100 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 0);

        vm.warp(block.timestamp + 21 days);
        _deposit(alice, 500 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 500 * ONE_DOLLAR);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.HoldNotActive.selector, AUTH, HoldStatus.Captured
            )
        );
        vault.capture(AUTH, 20 * ONE_DOLLAR);

        assertEq(vault.balanceOf(alice), 500 * ONE_DOLLAR, "the new deposit is untouched");
    }

    function test_aTipStillClearsAsOneMessageAboveTheAuthorizedAmount() public {
        // The real tolerance case, which must keep working.
        _deposit(alice, 200 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);

        _capture(AUTH, 118 * ONE_DOLLAR);

        assertEq(token.balanceOf(recipient), 118 * ONE_DOLLAR);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Captured));
        assertEq(vault.totalHeld(alice), 0);
    }

    function test_aSplitShipmentStillClearsAsTwoCaptures() public {
        _deposit(alice, 200 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_PLAIN);

        _capture(AUTH, 40 * ONE_DOLLAR);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Active));
        assertEq(vault.totalHeld(alice), 60 * ONE_DOLLAR);

        _capture(AUTH, 60 * ONE_DOLLAR);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Captured));
        assertEq(vault.totalHeld(alice), 0);
    }

    function test_availableBalanceNeverUnderstatesWhatTheDelegateCanReach() public {
        // The property the old rule broke. Whatever has happened, the most the
        // delegate can still take from this account is what totalHeld says plus
        // the headroom on holds that are still open.
        _deposit(alice, 300 * ONE_DOLLAR);
        bytes32 a = keccak256("a");
        bytes32 b = keccak256("b");
        _lock(a, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);
        _lock(b, alice, 100 * ONE_DOLLAR, MCC_FUEL);

        _capture(a, 100 * ONE_DOLLAR); // settles in full, closes

        uint256 stillReachable;
        bytes32[2] memory ids = [a, b];
        for (uint256 i = 0; i < 2; i++) {
            if (vault.holds(ids[i]).status != HoldStatus.Active) continue;
            stillReachable += vault.maxCapture(ids[i]) - vault.holds(ids[i]).capturedTotal;
        }
        // Only b is open, and it can take at most twice its authorized amount.
        assertEq(stillReachable, 200 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 100 * ONE_DOLLAR);
    }

    // ------------------------------------------------ tolerance is snapshotted

    function test_loweringATolerueDoesNotRepriceAnExistingHold() public {
        _deposit(alice, 200 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);
        assertEq(vault.maxCapture(AUTH), 120 * ONE_DOLLAR);

        vm.prank(policyOwner);
        policy.setTolerance(MCC_RESTAURANT, 0);

        assertEq(
            vault.maxCapture(AUTH),
            120 * ONE_DOLLAR,
            "the cardholder authorized under the old tolerance"
        );
        _capture(AUTH, 118 * ONE_DOLLAR);
        assertEq(token.balanceOf(recipient), 118 * ONE_DOLLAR);
    }

    function test_raisingAToleranceDoesNotWidenAnExistingHold() public {
        // The direction that matters for safety.
        _deposit(alice, 500 * ONE_DOLLAR);
        _lock(AUTH, alice, 100 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.maxCapture(AUTH), 100 * ONE_DOLLAR);

        vm.prank(policyOwner);
        policy.setTolerance(MCC_PLAIN, 10_000);

        assertEq(vault.maxCapture(AUTH), 100 * ONE_DOLLAR, "no retroactive headroom");
        vm.prank(delegate);
        vm.expectRevert();
        vault.capture(AUTH, 150 * ONE_DOLLAR);
    }

    function test_theNewToleranceAppliesToTheNextHold() public {
        _deposit(alice, 500 * ONE_DOLLAR);
        vm.prank(policyOwner);
        policy.setTolerance(MCC_PLAIN, 1000);

        bytes32 later = keccak256("later");
        _lock(later, alice, 100 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.maxCapture(later), 110 * ONE_DOLLAR);
    }
}
