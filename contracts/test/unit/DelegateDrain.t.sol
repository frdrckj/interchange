// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {BaseTest} from "../Base.t.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";
import {SpendingPolicy} from "../../src/SpendingPolicy.sol";
import {HoldStatus} from "../../src/interfaces/ISettlementVault.sol";

/// Regression against the delegate module class of failure.
///
/// The pattern this guards is the one that has bitten card-to-chain products
/// before: a module is given authority over user funds so it can reconcile card
/// timing against onchain state, the module's key is a hot key on an internet
/// facing machine, and the blast radius of that key turns out to be larger than
/// anyone drew on the diagram.
///
/// So the question these tests ask is not whether the delegate works. It is what
/// an attacker who owns the delegate key outright can actually do. Each test is
/// the attacker trying something and being told no.
contract DelegateDrainTest is BaseTest {
    address internal attacker = makeAddr("attacker");

    function setUp() public override {
        super.setUp();
        _deposit(alice, 500 * ONE_DOLLAR);
        _deposit(bob, 500 * ONE_DOLLAR);
    }

    function test_delegateCannotNameAWhereForTheMoney() public {
        // There is no destination parameter anywhere in the delegate surface.
        // Everything captured lands at the immutable settlement recipient, so the
        // most a stolen key can do is send funds to the merchant they were always
        // going to.
        bytes32 authId = keccak256("steal");
        _lock(authId, alice, 100 * ONE_DOLLAR, MCC_PLAIN);

        vm.prank(delegate);
        vault.capture(authId, 100 * ONE_DOLLAR);

        assertEq(token.balanceOf(recipient), 100 * ONE_DOLLAR);
        assertEq(token.balanceOf(delegate), 0, "delegate took nothing");
        assertEq(token.balanceOf(attacker), 0, "attacker took nothing");
    }

    function test_settlementRecipientCannotBeChanged() public view {
        // Immutable, so there is no setter to find and no storage slot to write.
        assertEq(vault.settlementRecipient(), recipient);
        assertEq(vault.delegate(), delegate);
    }

    function test_delegateCannotTakeMoreThanTheCardholderAuthorized() public {
        // The tolerance ceiling is the whole limit on how much a single
        // authorization can turn into.
        bytes32 authId = keccak256("overreach");
        _lock(authId, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.ExceedsCaptureTolerance.selector, 121 * ONE_DOLLAR, 120 * ONE_DOLLAR
            )
        );
        vault.capture(authId, 121 * ONE_DOLLAR);
    }

    function test_delegateCannotSalamiSlicePastTheAuthorizedAmount() public {
        // Many small captures must stop where one large one would. The hold
        // closes the moment the authorized amount has settled, so the unused
        // tolerance is not a reserve the delegate can come back for.
        bytes32 authId = keccak256("slices");
        _lock(authId, alice, 100 * ONE_DOLLAR, MCC_RESTAURANT);

        for (uint256 i = 0; i < 10; i++) {
            vm.prank(delegate);
            vault.capture(authId, 10 * ONE_DOLLAR);
        }
        assertEq(vault.holds(authId).capturedTotal, 100 * ONE_DOLLAR);
        assertEq(uint8(vault.holds(authId).status), uint8(HoldStatus.Captured));

        // The 20 percent headroom is gone with the hold, not left lying around.
        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.HoldNotActive.selector, authId, HoldStatus.Captured
            )
        );
        vault.capture(authId, 1);
    }

    function test_delegateCannotTouchAnAccountItHasNoHoldAgainst() public {
        // Reaching Bob's money requires a lock against Bob, which requires Bob to
        // have free balance, and it is still bounded by that balance.
        uint256 bobBefore = vault.balanceOf(bob);
        bytes32 authId = keccak256("bob");

        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(
                SettlementVault.InsufficientAvailable.selector, bobBefore + 1, bobBefore
            )
        );
        vault.lock(authId, bob, bobBefore + 1, uint64(block.timestamp + 1 days), MCC_PLAIN);
        assertEq(vault.balanceOf(bob), bobBefore);
    }

    function test_delegateCannotReduceABalanceWithoutGoingThroughLockAndCapture() public {
        // Invariant I6 as a unit test. Enumerate the delegate's entire surface
        // and confirm nothing but capture moves balanceOf downward.
        uint256 before = vault.balanceOf(alice);
        bytes32 authId = keccak256("i6");

        vm.startPrank(delegate);
        vault.lock(authId, alice, 50 * ONE_DOLLAR, uint64(block.timestamp + 1 days), MCC_PLAIN);
        assertEq(vault.balanceOf(alice), before, "lock is a reservation, not a spend");

        vault.release(authId);
        assertEq(vault.balanceOf(alice), before, "release gives it straight back");
        vm.stopPrank();

        bytes32 second = keccak256("i6b");
        _lock(second, alice, 50 * ONE_DOLLAR, MCC_PLAIN);
        vm.warp(block.timestamp + 8 days);
        vault.expire(second);
        assertEq(vault.balanceOf(alice), before, "expire gives it straight back");
    }

    function test_delegateCannotStopTheUserRecovering() public {
        // The delegate locks everything Alice has and then vanishes. Alice does
        // not need the delegate's cooperation to get it back.
        bytes32 authId = keccak256("hostage");
        _lock(authId, alice, 500 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.availableBalance(alice), 0);

        // Longest the delegate is permitted to hold anything.
        vm.warp(block.timestamp + vault.MAX_HOLD_DURATION() + 1);

        // Anyone at all, not just Alice, and not the delegate.
        vm.prank(attacker);
        vault.expire(authId);

        vm.prank(alice);
        vault.withdraw(500 * ONE_DOLLAR);
        assertEq(token.balanceOf(alice), 1000 * ONE_DOLLAR);
    }

    function test_delegateCannotParkFundsBeyondTheMaximumDuration() public {
        // The bound that makes the previous test's "eventually" a real number.
        bytes32 authId = keccak256("forever");
        vm.prank(delegate);
        vm.expectRevert(SettlementVault.ExpiryTooFarOut.selector);
        vault.lock(authId, alice, 1 * ONE_DOLLAR, type(uint64).max, MCC_PLAIN);
    }

    function test_delegateCannotWithdrawOnBehalfOfAUser() public {
        // withdraw is msg.sender only. There is no operator path.
        vm.prank(delegate);
        vm.expectRevert(
            abi.encodeWithSelector(SettlementVault.InsufficientAvailable.selector, 1, 0)
        );
        vault.withdraw(1);
    }

    function test_aCompromisedPolicyOwnerCannotUnboundTheTolerance() public {
        // Second key in the system. Even owning it, the ceiling holds.
        address stolenOwner = policyOwner;
        vm.prank(stolenOwner);
        vm.expectRevert(
            abi.encodeWithSelector(SpendingPolicy.ToleranceTooHigh.selector, uint16(10_001))
        );
        policy.setTolerance(MCC_PLAIN, 10_001);

        // The worst they can do is double a capture, which is still bounded by
        // the cardholder's own balance.
        vm.prank(stolenOwner);
        policy.setTolerance(MCC_PLAIN, 10_000);

        bytes32 authId = keccak256("maxtol");
        _lock(authId, alice, 100 * ONE_DOLLAR, MCC_PLAIN);
        assertEq(vault.maxCapture(authId), 200 * ONE_DOLLAR);

        vm.prank(delegate);
        vm.expectRevert();
        vault.capture(authId, 201 * ONE_DOLLAR);
    }

    function test_theVaultHoldsNoMoreThanItOwes() public {
        // Whatever the delegate does, the token balance of the vault stays equal
        // to the sum of what it says it is holding for people.
        bytes32 a = keccak256("acct-a");
        bytes32 b = keccak256("acct-b");
        _lock(a, alice, 200 * ONE_DOLLAR, MCC_RESTAURANT);
        _lock(b, bob, 300 * ONE_DOLLAR, MCC_FUEL);
        _capture(a, 220 * ONE_DOLLAR);
        _capture(b, 150 * ONE_DOLLAR);

        assertEq(
            token.balanceOf(address(vault)),
            vault.balanceOf(alice) + vault.balanceOf(bob),
            "vault holds exactly what it owes"
        );
        assertEq(token.balanceOf(recipient), vault.totalSettledOut());
    }
}
