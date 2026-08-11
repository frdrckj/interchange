// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {CommonBase} from "forge-std/Base.sol";
import {StdCheats} from "forge-std/StdCheats.sol";
import {StdUtils} from "forge-std/StdUtils.sol";
import {MockUSDC} from "../../src/mocks/MockUSDC.sol";
import {SettlementVault} from "../../src/SettlementVault.sol";
import {Hold, HoldStatus} from "../../src/interfaces/ISettlementVault.sol";

/// Drives the vault the way the world would: a handful of cardholders, a
/// delegate taking holds against them, captures that sometimes overshoot into
/// the tolerance band, and time moving forward underneath all of it.
///
/// Inputs are bounded so most calls land, but not so tightly that the handler
/// ends up restating the vault's own preconditions. Where a call is allowed to
/// revert, the counters below record how often it did not, and the invariant
/// suite asserts on those so a run that quietly does nothing cannot pass.
contract Handler is CommonBase, StdCheats, StdUtils {
    SettlementVault public immutable vault;
    MockUSDC public immutable token;
    address public immutable delegate;

    address[] public actors;
    bytes32[] public authIds;

    // Coverage counters, checked in afterInvariant().
    uint256 public deposits;
    uint256 public withdrawals;
    uint256 public locks;
    uint256 public captures;
    uint256 public overToleranceCaptures;
    uint256 public releases;
    uint256 public expiries;

    // Ghosts, for the conservation invariant.
    uint256 public ghostDeposited;
    uint256 public ghostWithdrawn;

    uint16[4] private mccs = [5812, 5541, 7011, 5999];

    constructor(
        SettlementVault vault_,
        MockUSDC token_,
        address delegate_,
        address[] memory actors_
    ) {
        vault = vault_;
        token = token_;
        delegate = delegate_;
        actors = actors_;
    }

    function actorCount() external view returns (uint256) {
        return actors.length;
    }

    function authIdCount() external view returns (uint256) {
        return authIds.length;
    }

    function actorAt(uint256 i) external view returns (address) {
        return actors[i];
    }

    function authIdAt(uint256 i) external view returns (bytes32) {
        return authIds[i];
    }

    function _actor(uint256 seed) private view returns (address) {
        return actors[bound(seed, 0, actors.length - 1)];
    }

    // ------------------------------------------------------------- actions

    function deposit(uint256 actorSeed, uint256 amount) external {
        address who = _actor(actorSeed);
        amount = bound(amount, 1, 10_000e6);
        token.mint(who, amount);
        vm.startPrank(who);
        token.approve(address(vault), amount);
        vault.deposit(amount);
        vm.stopPrank();
        ghostDeposited += amount;
        deposits++;
    }

    function withdraw(uint256 actorSeed, uint256 amount) external {
        address who = _actor(actorSeed);
        uint256 free = vault.availableBalance(who);
        if (free == 0) return;
        amount = bound(amount, 1, free);
        vm.prank(who);
        vault.withdraw(amount);
        ghostWithdrawn += amount;
        withdrawals++;
    }

    function lock(uint256 actorSeed, uint256 amount, uint256 durationSeed, uint256 mccSeed)
        external
    {
        address who = _actor(actorSeed);
        uint256 free = vault.availableBalance(who);
        if (free == 0) return;
        amount = bound(amount, 1, free);
        // Kept well under the warp step so holds actually reach their expiry
        // inside a sequence. The 30 day ceiling itself is covered by a unit test;
        // what matters here is that the expiry path runs often.
        uint64 duration = uint64(bound(durationSeed, 1 hours, 7 days));
        uint16 mcc = mccs[bound(mccSeed, 0, mccs.length - 1)];

        bytes32 authId = keccak256(abi.encodePacked(authIds.length, who, amount, block.timestamp));
        vm.prank(delegate);
        vault.lock(authId, who, amount, uint64(block.timestamp) + duration, mcc);
        authIds.push(authId);
        locks++;
    }

    /// Sometimes settles inside the authorized amount, sometimes reaches into the
    /// tolerance band, which is the case that draws on free balance.
    function capture(uint256 holdSeed, uint256 amount, bool reachForTolerance) external {
        if (authIds.length == 0) return;
        bytes32 authId = authIds[bound(holdSeed, 0, authIds.length - 1)];
        Hold memory h = vault.holds(authId);
        if (h.status != HoldStatus.Active) return;
        // forge-lint: disable-next-line(block-timestamp)
        if (block.timestamp > h.expiry) return;

        uint256 ceiling = vault.maxCapture(authId);
        if (h.capturedTotal >= ceiling) return;
        uint256 room = ceiling - h.capturedTotal;

        // The most this capture could possibly settle: everything the hold still
        // reserves, plus whatever is genuinely free on the account. Bounding to
        // the whole balance instead would make every tolerance call revert and
        // the branch would never get exercised.
        uint256 authorizedRoom = h.capturedTotal >= h.amount ? 0 : h.amount - h.capturedTotal;
        uint256 spendable =
            vault.balanceOf(h.account) - (vault.totalHeld(h.account) - authorizedRoom);
        if (spendable == 0) return;
        uint256 cap = room < spendable ? room : spendable;

        uint256 lo = 1;
        if (reachForTolerance && authorizedRoom < cap) {
            // Push past the authorized amount on purpose.
            lo = authorizedRoom + 1;
        }
        if (lo > cap) lo = cap;
        amount = bound(amount, lo, cap);

        vm.prank(delegate);
        vault.capture(authId, amount);
        captures++;
        if (h.capturedTotal + amount > h.amount) overToleranceCaptures++;
    }

    function release(uint256 holdSeed) external {
        if (authIds.length == 0) return;
        bytes32 authId = authIds[bound(holdSeed, 0, authIds.length - 1)];
        if (vault.holds(authId).status != HoldStatus.Active) return;
        vm.prank(delegate);
        vault.release(authId);
        releases++;
    }

    /// Permissionless on purpose: a random address, never the delegate.
    function expire(uint256 holdSeed, uint256 callerSeed) external {
        if (authIds.length == 0) return;
        bytes32 authId = authIds[bound(holdSeed, 0, authIds.length - 1)];
        Hold memory h = vault.holds(authId);
        if (h.status != HoldStatus.Active) return;
        // forge-lint: disable-next-line(block-timestamp)
        if (block.timestamp <= h.expiry) return;

        address caller = address(uint160(bound(callerSeed, 1, type(uint160).max)));
        if (caller == delegate) return;
        vm.prank(caller);
        vault.expire(authId);
        expiries++;
    }

    /// Time has to move or nothing ever expires.
    function warp(uint256 secondsSeed) external {
        uint256 step = bound(secondsSeed, 1 minutes, 10 days);
        vm.warp(block.timestamp + step);
    }
}
