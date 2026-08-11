// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {BaseTest} from "../Base.t.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";
import {Hold, HoldStatus} from "../../src/interfaces/ISettlementVault.sol";

contract SettlementVaultTest is BaseTest {
    bytes32 internal constant AUTH = keccak256("auth-1");
    bytes32 internal constant AUTH2 = keccak256("auth-2");

    // ------------------------------------------------------------ deposit

    function test_depositCreditsTheCallerAndMovesTokens() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 100 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 100 * ONE_DOLLAR);
        assertEq(token.balanceOf(address(vault)), 100 * ONE_DOLLAR);
    }

    function test_depositOfZeroReverts() public {
        vm.prank(alice);
        vm.expectRevert(SettlementVault.ZeroAmount.selector);
        vault.deposit(0);
    }

    // ----------------------------------------------------------- withdraw

    function test_withdrawIsCappedByHeldFundsNotDelayed() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 30 * ONE_DOLLAR, MCC_PLAIN);

        // The 70 that is not held is still liquid, right now.
        vm.prank(alice);
        vault.withdraw(70 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 30 * ONE_DOLLAR);
        assertEq(token.balanceOf(alice), 970 * ONE_DOLLAR);
    }

    function test_withdrawCannotReachHeldFunds() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 30 * ONE_DOLLAR, MCC_PLAIN);

        vm.prank(alice);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.InsufficientAvailable.selector, 71 * ONE_DOLLAR, 70 * ONE_DOLLAR
            )
        );
        vault.withdraw(71 * ONE_DOLLAR);
    }

    // --------------------------------------------------------------- lock

    function test_lockReservesWithoutMovingTokens() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        uint256 vaultBefore = token.balanceOf(address(vault));

        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_RESTAURANT);

        assertEq(vault.totalHeld(alice), 40 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 60 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 100 * ONE_DOLLAR, "a hold is not a spend");
        assertEq(token.balanceOf(address(vault)), vaultBefore, "no tokens moved");

        Hold memory h = vault.holds(AUTH);
        assertEq(uint8(h.status), uint8(HoldStatus.Active));
        assertEq(h.amount, 40 * ONE_DOLLAR);
        assertEq(h.capturedTotal, 0);
        assertEq(h.mcc, MCC_RESTAURANT);
    }

    function test_onlyTheDelegateCanLock() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        vm.prank(alice);
        vm.expectRevert(SettlementVault.NotDelegate.selector);
        vault.lock(AUTH, alice, 1, uint64(block.timestamp + 1 days), MCC_PLAIN);
    }

    function test_reusingAnAuthIdReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 10 * ONE_DOLLAR, MCC_PLAIN);

        vm.prank(delegate);
        vm.expectRevert(abi.encodeWithSelector(SettlementVault.AuthIdAlreadyUsed.selector, AUTH));
        vault.lock(AUTH, alice, 10 * ONE_DOLLAR, uint64(block.timestamp + 1 days), MCC_PLAIN);
    }

    function test_aReplayedAuthIdIsRejectedEvenAfterTheHoldClosed() public {
        // Replay protection has to outlive the hold, or a captured authorization
        // could be locked again against the same reference.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 10 * ONE_DOLLAR, MCC_PLAIN);
        _capture(AUTH, 10 * ONE_DOLLAR);

        vm.prank(delegate);
        vm.expectRevert(abi.encodeWithSelector(SettlementVault.AuthIdAlreadyUsed.selector, AUTH));
        vault.lock(AUTH, alice, 10 * ONE_DOLLAR, uint64(block.timestamp + 1 days), MCC_PLAIN);
    }

    function test_lockBeyondAvailableBalanceReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.InsufficientAvailable.selector, 101 * ONE_DOLLAR, 100 * ONE_DOLLAR
            )
        );
        vault.lock(AUTH, alice, 101 * ONE_DOLLAR, uint64(block.timestamp + 1 days), MCC_PLAIN);
    }

    function test_lockCannotOutliveTheMaximumHoldDuration() public {
        // Without this bound a stolen delegate key could park funds forever and
        // the permissionless escape hatch would never open.
        _deposit(alice, 100 * ONE_DOLLAR);
        uint64 tooFar = uint64(block.timestamp) + vault.MAX_HOLD_DURATION() + 1;

        vm.prank(delegate);
        vm.expectRevert(SettlementVault.ExpiryTooFarOut.selector);
        vault.lock(AUTH, alice, 1 * ONE_DOLLAR, tooFar, MCC_PLAIN);
    }

    function test_lockWithAnExpiryInThePastReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        vm.prank(delegate);
        vm.expectRevert(SettlementVault.ExpiryInThePast.selector);
        vault.lock(AUTH, alice, 1 * ONE_DOLLAR, uint64(block.timestamp), MCC_PLAIN);
    }

    // ------------------------------------------------------------ capture

    function test_captureSendsFundsToTheSettlementRecipient() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        _capture(AUTH, 40 * ONE_DOLLAR);

        assertEq(token.balanceOf(recipient), 40 * ONE_DOLLAR);
        assertEq(vault.totalSettledOut(), 40 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 60 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 0);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Captured));
    }

    function test_partialCapturesAccumulate() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);

        _capture(AUTH, 15 * ONE_DOLLAR);
        assertEq(vault.holds(AUTH).capturedTotal, 15 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 25 * ONE_DOLLAR, "the rest stays reserved");
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Active));

        _capture(AUTH, 25 * ONE_DOLLAR);
        assertEq(vault.holds(AUTH).capturedTotal, 40 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 0);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Captured));
        assertEq(token.balanceOf(recipient), 40 * ONE_DOLLAR);
    }

    function test_tipAdjustmentWithinToleranceIsAllowed() public {
        // 20 percent at a restaurant. Auth 50, clearing 58.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 50 * ONE_DOLLAR, MCC_RESTAURANT);

        assertEq(vault.maxCapture(AUTH), 60 * ONE_DOLLAR);
        _capture(AUTH, 58 * ONE_DOLLAR);

        assertEq(token.balanceOf(recipient), 58 * ONE_DOLLAR);
        assertEq(vault.balanceOf(alice), 42 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 0, "the hold is fully consumed");
        // The authorized amount has settled, so the hold closes. Leaving it open
        // on its unused tolerance would keep a claim on the account that
        // totalHeld does not show. See HoldClosure.t.sol.
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Captured));
    }

    function test_captureAboveToleranceReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 50 * ONE_DOLLAR, MCC_RESTAURANT);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.ExceedsCaptureTolerance.selector, 61 * ONE_DOLLAR, 60 * ONE_DOLLAR
            )
        );
        vault.capture(AUTH, 61 * ONE_DOLLAR);
    }

    function test_anMccWithNoToleranceCannotOvercaptureByOneUnit() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 50 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.maxCapture(AUTH), 50 * ONE_DOLLAR);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.ExceedsCaptureTolerance.selector,
                50 * ONE_DOLLAR + 1,
                50 * ONE_DOLLAR
            )
        );
        vault.capture(AUTH, 50 * ONE_DOLLAR + 1);
    }

    function test_theToleranceSliceComesOutOfAvailableBalance() public {
        // Auth 50 at a restaurant, clearing 60. Only 50 was ever reserved, so the
        // extra 10 has to be covered by funds the user still has free.
        _deposit(alice, 55 * ONE_DOLLAR);
        _lock(AUTH, alice, 50 * ONE_DOLLAR, MCC_RESTAURANT);
        assertEq(vault.availableBalance(alice), 5 * ONE_DOLLAR);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.InsufficientAvailable.selector, 60 * ONE_DOLLAR, 55 * ONE_DOLLAR
            )
        );
        vault.capture(AUTH, 60 * ONE_DOLLAR);
    }

    function test_captureAfterExpiryReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);

        vm.warp(block.timestamp + 8 days);
        vm.prank(delegate);
        vm.expectRevert(abi.encodeWithSelector(SettlementVault.HoldExpired.selector, AUTH));
        vault.capture(AUTH, 1 * ONE_DOLLAR);
    }

    function test_onlyTheDelegateCanCapture() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        vm.prank(bob);
        vm.expectRevert(SettlementVault.NotDelegate.selector);
        vault.capture(AUTH, 1);
    }

    function test_captureAgainstAnUnknownAuthIdReverts() public {
        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.HoldNotActive.selector, keccak256("nope"), HoldStatus.None
            )
        );
        vault.capture(keccak256("nope"), 1);
    }

    // ------------------------------------------------------------ release

    function test_releaseReturnsTheUncapturedRemainder() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        _capture(AUTH, 15 * ONE_DOLLAR);

        vm.prank(delegate);
        vault.release(AUTH);

        assertEq(vault.totalHeld(alice), 0);
        assertEq(vault.availableBalance(alice), 85 * ONE_DOLLAR);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Released));
    }

    function test_aReleasedHoldCannotBeCaptured() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        vm.prank(delegate);
        vault.release(AUTH);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.HoldNotActive.selector, AUTH, HoldStatus.Released
            )
        );
        vault.capture(AUTH, 1);
    }

    // ------------------------------------------------------------- expire

    function test_anyoneCanExpireAStaleHold() public {
        // The self custody guarantee. Bob is a stranger, and the delegate is gone.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);

        vm.warp(block.timestamp + 7 days + 1);
        vm.prank(bob);
        vault.expire(AUTH);

        assertEq(vault.totalHeld(alice), 0);
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Expired));

        vm.prank(alice);
        vault.withdraw(100 * ONE_DOLLAR);
        assertEq(token.balanceOf(alice), 1000 * ONE_DOLLAR);
    }

    function test_expiringEarlyReverts() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        vm.expectRevert(abi.encodeWithSelector(SettlementVault.HoldNotYetExpired.selector, AUTH));
        vault.expire(AUTH);
    }

    function test_expireReturnsOnlyWhatWasNotCaptured() public {
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 40 * ONE_DOLLAR, MCC_PLAIN);
        _capture(AUTH, 10 * ONE_DOLLAR);

        vm.warp(block.timestamp + 8 days);
        vault.expire(AUTH);

        assertEq(vault.totalHeld(alice), 0);
        assertEq(vault.balanceOf(alice), 90 * ONE_DOLLAR);
        assertEq(vault.availableBalance(alice), 90 * ONE_DOLLAR);
    }

    // ------------------------------------------------------ state machine

    function test_aClosedHoldNeverGoesBackToActive() public {
        _deposit(alice, 300 * ONE_DOLLAR);

        bytes32[3] memory ids = [keccak256("a"), keccak256("b"), keccak256("c")];
        for (uint256 i = 0; i < 3; i++) {
            _lock(ids[i], alice, 10 * ONE_DOLLAR, MCC_PLAIN);
        }

        _capture(ids[0], 10 * ONE_DOLLAR);
        vm.prank(delegate);
        vault.release(ids[1]);
        vm.warp(block.timestamp + 8 days);
        vault.expire(ids[2]);

        HoldStatus[3] memory expected =
            [HoldStatus.Captured, HoldStatus.Released, HoldStatus.Expired];
        for (uint256 i = 0; i < 3; i++) {
            assertEq(uint8(vault.holds(ids[i]).status), uint8(expected[i]));
            // Every path back into the hold is closed.
            vm.prank(delegate);
            vm.expectRevert();
            vault.capture(ids[i], 1);
            vm.prank(delegate);
            vm.expectRevert();
            vault.release(ids[i]);
            vm.expectRevert();
            vault.expire(ids[i]);
        }
    }

    // ------------------------------------------------ multiple concurrent

    function test_severalHoldsOnOneAccountStayIndependent() public {
        // The hotel case. Each capture names its own authId, so there is no
        // ordering question across overlapping holds.
        _deposit(alice, 100 * ONE_DOLLAR);
        _lock(AUTH, alice, 30 * ONE_DOLLAR, MCC_HOTEL);
        _lock(AUTH2, alice, 20 * ONE_DOLLAR, MCC_HOTEL);
        assertEq(vault.totalHeld(alice), 50 * ONE_DOLLAR);

        _capture(AUTH2, 20 * ONE_DOLLAR);
        assertEq(vault.totalHeld(alice), 30 * ONE_DOLLAR, "only the named hold moved");
        assertEq(uint8(vault.holds(AUTH).status), uint8(HoldStatus.Active));
        assertEq(vault.holds(AUTH).capturedTotal, 0);
    }

    // ----------------------------------------------------- authId agreement

    function test_authIdMatchesTheSwitchDerivation() public pure {
        // keccak256 over the concatenated ASCII of rrn, stan and acquirer id.
        // Phase 4 asserts the Rust side produces the same bytes for the same
        // inputs, so a change on either side breaks a test rather than silently
        // orphaning every hold the switch has ever taken.
        bytes32 expected = keccak256(abi.encodePacked("622307000002", "000002", "12345678901"));
        assertEq(expected, 0x2ee11f62e8f8b39b28b7a2dcea1dcd7680f293eaef53b08b587c819d4e376430);
    }
}
