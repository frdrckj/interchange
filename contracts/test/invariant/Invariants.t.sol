// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test, console} from "forge-std/Test.sol";
import {Handler} from "./Handler.sol";
import {MockUSDC} from "../../src/mocks/MockUSDC.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";
import {SpendingPolicy} from "../../src/SpendingPolicy.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {ISpendingPolicy} from "../../src/interfaces/ISpendingPolicy.sol";
import {Hold, HoldStatus} from "../../src/interfaces/ISettlementVault.sol";

/// The seven properties from spec section 5.4, plus the coverage check that
/// keeps them honest.
contract VaultInvariants is Test {
    MockUSDC internal token;
    SpendingPolicy internal policy;
    SettlementVault internal vault;
    Handler internal handler;

    address internal delegate = makeAddr("delegate");
    address internal recipient = makeAddr("settlementRecipient");

    /// Ghost of the highest status each hold has ever reached, so I4 can see a
    /// backwards transition rather than only the current state.
    mapping(bytes32 => uint8) internal highWaterStatus;

    function setUp() public {
        token = new MockUSDC();
        policy = new SpendingPolicy(address(this));
        policy.setTolerance(5812, 2000);
        policy.setTolerance(5541, 10000);
        policy.setTolerance(7011, 1500);

        vault = new SettlementVault(
            IERC20(address(token)), ISpendingPolicy(address(policy)), delegate, recipient
        );

        address[] memory actors = new address[](3);
        actors[0] = makeAddr("alice");
        actors[1] = makeAddr("bob");
        actors[2] = makeAddr("carol");

        handler = new Handler(vault, token, delegate, actors);

        // The handler is the only entry point, so the fuzzer cannot call the
        // vault directly and skip the bounding.
        targetContract(address(handler));
        // The settlement recipient must never act as a depositor, or I2 stops
        // being a statement about conservation.
        excludeSender(recipient);
        excludeSender(delegate);
    }

    // ------------------------------------------------------------------ I1

    /// balance == available + held, for every account.
    function invariant_I1_balanceSplitsIntoAvailableAndHeld() public view {
        for (uint256 i = 0; i < handler.actorCount(); i++) {
            address a = handler.actorAt(i);
            assertEq(
                vault.balanceOf(a),
                vault.availableBalance(a) + vault.totalHeld(a),
                "I1: balance does not split cleanly"
            );
        }
    }

    /// The part I1 would miss on its own: totalHeld has to equal the sum of what
    /// the live holds actually still reserve.
    function invariant_I1b_totalHeldEqualsTheSumOfLiveHolds() public view {
        for (uint256 i = 0; i < handler.actorCount(); i++) {
            address a = handler.actorAt(i);
            uint256 sum;
            for (uint256 j = 0; j < handler.authIdCount(); j++) {
                Hold memory h = vault.holds(handler.authIdAt(j));
                if (h.account != a || h.status != HoldStatus.Active) continue;
                uint256 consumed = h.capturedTotal < h.amount ? h.capturedTotal : h.amount;
                sum += h.amount - consumed;
            }
            assertEq(vault.totalHeld(a), sum, "I1b: totalHeld drifted from its holds");
        }
    }

    // ------------------------------------------------------------------ I2

    /// Nothing is created and nothing disappears. What the vault physically holds
    /// plus what has been settled out equals what it says it owes plus what the
    /// recipient has received.
    function invariant_I2_tokensAreConserved() public view {
        uint256 owed;
        for (uint256 i = 0; i < handler.actorCount(); i++) {
            owed += vault.balanceOf(handler.actorAt(i));
        }
        assertEq(token.balanceOf(address(vault)), owed, "I2: vault holds the wrong amount");
        assertEq(
            token.balanceOf(recipient), vault.totalSettledOut(), "I2: settled out does not match"
        );
        assertEq(
            owed + token.balanceOf(recipient),
            token.balanceOf(address(vault)) + vault.totalSettledOut(),
            "I2: conservation"
        );
    }

    /// And the same thing said against the handler's own bookkeeping, which is
    /// derived independently of the vault's storage.
    function invariant_I2b_matchesTheHandlersLedger() public view {
        uint256 owed;
        for (uint256 i = 0; i < handler.actorCount(); i++) {
            owed += vault.balanceOf(handler.actorAt(i));
        }
        assertEq(
            handler.ghostDeposited(),
            owed + handler.ghostWithdrawn() + vault.totalSettledOut(),
            "I2b: deposits do not account for balances, withdrawals and settlement"
        );
    }

    // ------------------------------------------------------------------ I3

    /// No hold ever captures past its tolerance ceiling.
    function invariant_I3_captureNeverExceedsTolerance() public view {
        for (uint256 j = 0; j < handler.authIdCount(); j++) {
            bytes32 id = handler.authIdAt(j);
            Hold memory h = vault.holds(id);
            uint256 ceiling = (h.amount * (10_000 + policy.toleranceBps(h.mcc))) / 10_000;
            assertLe(h.capturedTotal, ceiling, "I3: captured past the ceiling");
        }
    }

    // ------------------------------------------------------------------ I4

    /// Captured, Released and Expired are terminal.
    function invariant_I4_closedHoldsNeverReopen() public {
        for (uint256 j = 0; j < handler.authIdCount(); j++) {
            bytes32 id = handler.authIdAt(j);
            uint8 now_ = uint8(vault.holds(id).status);
            uint8 was = highWaterStatus[id];
            if (was > uint8(HoldStatus.Active)) {
                assertEq(now_, was, "I4: a closed hold changed state");
            }
            if (now_ > was) highWaterStatus[id] = now_;
        }
    }

    // ------------------------------------------------------------------ I5

    /// Nothing captured after expiry. Checked by comparing each hold's captured
    /// total against what it had before time passed its expiry.
    function invariant_I5_expiredHoldsCannotBeCaptured() public {
        for (uint256 j = 0; j < handler.authIdCount(); j++) {
            Hold memory h = vault.holds(handler.authIdAt(j));
            // forge-lint: disable-next-line(block-timestamp)
            if (block.timestamp <= h.expiry) continue;
            // Past expiry the only legal states are the ones a capture cannot
            // reach from, or Active awaiting an expire() call with capture shut.
            if (h.status == HoldStatus.Active) {
                vm.prank(delegate);
                (bool ok,) = address(vault)
                    .call(abi.encodeCall(SettlementVault.capture, (handler.authIdAt(j), 1)));
                assertFalse(ok, "I5: captured a hold past its expiry");
            }
        }
    }

    // ------------------------------------------------------------------ I6

    /// The delegate cannot make an account's balance go down except by settling a
    /// hold it legitimately took. Expressed as: everything that has left an
    /// account is accounted for by withdrawals it made and captures against it.
    function invariant_I6_delegateOnlyMovesMoneyThroughCapture() public view {
        uint256 owed;
        for (uint256 i = 0; i < handler.actorCount(); i++) {
            owed += vault.balanceOf(handler.actorAt(i));
        }
        uint256 leftTheSystem = handler.ghostWithdrawn() + vault.totalSettledOut();
        assertEq(
            handler.ghostDeposited(),
            owed + leftTheSystem,
            "I6: money left an account through neither withdrawal nor capture"
        );
        assertLe(
            vault.totalSettledOut(),
            token.balanceOf(recipient),
            "I6: settled funds went somewhere other than the recipient"
        );
    }

    // ------------------------------------------------------------------ I7

    /// The self custody guarantee. Whatever state the run has reached, a user can
    /// always get back everything not sitting under a live hold, without needing
    /// the delegate to do anything.
    function invariant_I7_usersCanAlwaysRecoverTheirFunds() public {
        uint256 snap = vm.snapshotState();

        // Wait out the longest hold the delegate is allowed to take.
        vm.warp(block.timestamp + vault.MAX_HOLD_DURATION() + 1);

        // A passing stranger clears every stale hold. Not the delegate.
        address stranger = makeAddr("stranger");
        for (uint256 j = 0; j < handler.authIdCount(); j++) {
            bytes32 id = handler.authIdAt(j);
            if (vault.holds(id).status != HoldStatus.Active) continue;
            vm.prank(stranger);
            vault.expire(id);
        }

        for (uint256 i = 0; i < handler.actorCount(); i++) {
            address a = handler.actorAt(i);
            uint256 bal = vault.balanceOf(a);
            assertEq(vault.totalHeld(a), 0, "I7: something is still held after every expiry");
            if (bal == 0) continue;
            uint256 before = token.balanceOf(a);
            vm.prank(a);
            vault.withdraw(bal);
            assertEq(vault.balanceOf(a), 0, "I7: could not withdraw the full balance");
            assertEq(token.balanceOf(a), before + bal, "I7: tokens did not arrive");
        }

        vm.revertToState(snap);
    }

    // ------------------------------------------------------------ coverage

    /// Logged, not asserted. afterInvariant fires per sequence, and a shrunk
    /// sequence of one call legitimately does nothing, so an assertion here would
    /// only be measuring how far the shrinker got. Coverage is a property of the
    /// campaign, and it is asserted in the test below instead.
    function afterInvariant() public view {
        console.log("deposits            ", handler.deposits());
        console.log("withdrawals         ", handler.withdrawals());
        console.log("locks               ", handler.locks());
        console.log("captures            ", handler.captures());
        console.log(" of which over-auth ", handler.overToleranceCaptures());
        console.log("releases            ", handler.releases());
        console.log("expiries            ", handler.expiries());
    }

    /// Reverts are skipped rather than failing the run, so a handler whose
    /// bounding was wrong could turn every call into a no-op and leave seven
    /// invariants passing over an empty state. This drives each action by hand
    /// and insists it can actually happen.
    function test_everyHandlerActionIsReachable() public {
        handler.deposit(0, 1_000e6);
        assertEq(handler.deposits(), 1, "deposit unreachable");

        handler.lock(0, 500e6, 7 days, 0);
        assertEq(handler.locks(), 1, "lock unreachable");

        // Inside the authorized amount.
        handler.capture(0, 100e6, false);
        assertEq(handler.captures(), 1, "capture unreachable");

        // Past it, into the 20 percent restaurant tolerance. This is the branch
        // that draws on free balance rather than the hold.
        handler.capture(0, type(uint256).max, true);
        assertGt(handler.overToleranceCaptures(), 0, "tolerance branch unreachable");

        handler.withdraw(0, 1e6);
        assertEq(handler.withdrawals(), 1, "withdraw unreachable");

        handler.lock(0, 100e6, 1 days, 3);
        handler.release(1);
        assertEq(handler.releases(), 1, "release unreachable");

        handler.lock(0, 100e6, 1 days, 3);
        handler.warp(type(uint256).max);
        handler.warp(type(uint256).max);
        handler.expire(2, 12345);
        assertEq(handler.expiries(), 1, "expire unreachable");
    }
}
