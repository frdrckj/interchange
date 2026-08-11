// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {SafeERC20} from "@openzeppelin/contracts/token/ERC20/utils/SafeERC20.sol";
import {ISettlementVault, Hold, HoldStatus} from "./interfaces/ISettlementVault.sol";
import {ISpendingPolicy} from "./interfaces/ISpendingPolicy.sol";

/// @notice Holds cardholder funds and settles authorized card transactions.
///
/// The switch approves a card transaction against its own view of the balance
/// and calls `lock` afterwards, so this contract is the second half of a race it
/// does not control. Everything here is arranged so that losing that race costs
/// the switch a reverted transaction rather than costing the user their money.
///
/// No delegatecall, no proxy, no upgrade path. The delegate is a hot key on a
/// machine answering card traffic, so the interesting question is not what it
/// can do when it works but what it can do when it is stolen. The answer is
/// bounded by three things: captured funds only ever move to one immutable
/// address, a hold cannot outlive MAX_HOLD_DURATION, and anyone can expire a
/// stale hold without the delegate's help.
contract SettlementVault is ISettlementVault {
    using SafeERC20 for IERC20;

    /// @dev The cap on how long a delegate may keep funds locked. Without it,
    /// a compromised delegate could set an expiry a century out and the user's
    /// escape hatch would never open, which would make the self custody claim
    /// false. Card networks release unclaimed auths well inside this.
    uint64 public constant MAX_HOLD_DURATION = 30 days;

    uint256 private constant BPS = 10_000;

    IERC20 public immutable token;
    ISpendingPolicy public immutable policy;

    /// @dev The switch. Immutable, because rotating it is a redeploy and a
    /// redeploy is a decision someone should have to make deliberately.
    address public immutable delegate;

    /// @dev Where captured funds go. The delegate never names a destination, so
    /// a stolen key cannot redirect settlement.
    address public immutable settlementRecipient;

    /// @notice Everything a user has deposited and not withdrawn, held or not.
    mapping(address account => uint256) public balanceOf;

    /// @notice The part of `balanceOf` reserved by active holds.
    mapping(address account => uint256) public totalHeld;

    mapping(bytes32 authId => Hold) private _holds;

    /// @notice Cumulative amount sent to the settlement recipient.
    uint256 public totalSettledOut;

    event Deposited(address indexed account, uint256 amount);
    event Withdrawn(address indexed account, uint256 amount);
    event Locked(
        bytes32 indexed authId, address indexed account, uint256 amount, uint64 expiry, uint16 mcc
    );
    event Captured(
        bytes32 indexed authId, address indexed account, uint256 amount, uint256 capturedTotal
    );
    event Released(bytes32 indexed authId, address indexed account, uint256 returned);
    event Expired(bytes32 indexed authId, address indexed account, uint256 returned);

    error NotDelegate();
    error ZeroAddress();
    error ZeroAmount();
    error AuthIdAlreadyUsed(bytes32 authId);
    error HoldNotActive(bytes32 authId, HoldStatus status);
    error HoldExpired(bytes32 authId);
    error HoldNotYetExpired(bytes32 authId);
    error ExpiryInThePast();
    error ExpiryTooFarOut();
    error InsufficientAvailable(uint256 requested, uint256 available);
    error ExceedsCaptureTolerance(uint256 requested, uint256 maximum);

    constructor(
        IERC20 token_,
        ISpendingPolicy policy_,
        address delegate_,
        address settlementRecipient_
    ) {
        if (
            address(token_) == address(0) || address(policy_) == address(0)
                || delegate_ == address(0) || settlementRecipient_ == address(0)
        ) {
            revert ZeroAddress();
        }
        token = token_;
        policy = policy_;
        delegate = delegate_;
        settlementRecipient = settlementRecipient_;
    }

    // The block.timestamp lints below are acknowledged rather than fixed. A
    // validator can nudge the timestamp by seconds; a hold lives for days. The
    // only thing that shifts is whether an expiry lands one block earlier, which
    // costs nobody anything and is the same slack card networks already tolerate.

    modifier onlyDelegate() {
        if (msg.sender != delegate) revert NotDelegate();
        _;
    }

    // ---------------------------------------------------------------- user

    function deposit(uint256 amount) external {
        if (amount == 0) revert ZeroAmount();
        balanceOf[msg.sender] += amount;
        token.safeTransferFrom(msg.sender, address(this), amount);
        emit Deposited(msg.sender, amount);
    }

    /// @notice Take funds out, up to whatever is not reserved by a live hold.
    /// @dev Capped rather than delayed. The user's own money stays liquid, and
    /// the switch losing a race against this shows up as a reverted lock, which
    /// the reconciler reports rather than the user paying for.
    function withdraw(uint256 amount) external {
        if (amount == 0) revert ZeroAmount();
        uint256 free = availableBalance(msg.sender);
        if (amount > free) revert InsufficientAvailable(amount, free);
        balanceOf[msg.sender] -= amount;
        token.safeTransfer(msg.sender, amount);
        emit Withdrawn(msg.sender, amount);
    }

    function availableBalance(address account) public view returns (uint256) {
        return balanceOf[account] - totalHeld[account];
    }

    function holds(bytes32 authId) external view returns (Hold memory) {
        return _holds[authId];
    }

    /// @notice The most this hold may ever capture in total, tolerance included.
    function maxCapture(bytes32 authId) public view returns (uint256) {
        Hold storage h = _holds[authId];
        return _applyTolerance(h.amount, h.toleranceBps);
    }

    // ------------------------------------------------------------ delegate

    function lock(bytes32 authId, address account, uint256 amount, uint64 expiry, uint16 mcc)
        external
        onlyDelegate
    {
        if (amount == 0) revert ZeroAmount();
        if (account == address(0)) revert ZeroAddress();
        // An authId is keccak256(rrn, stan, acquirerId). Reusing one would let a
        // replayed authorization lock a second time against the same reference.
        if (_holds[authId].status != HoldStatus.None) revert AuthIdAlreadyUsed(authId);
        // forge-lint: disable-next-line(block-timestamp)
        if (expiry <= block.timestamp) revert ExpiryInThePast();
        // forge-lint: disable-next-line(block-timestamp)
        if (expiry > block.timestamp + MAX_HOLD_DURATION) revert ExpiryTooFarOut();

        uint256 free = availableBalance(account);
        if (amount > free) revert InsufficientAvailable(amount, free);

        totalHeld[account] += amount;
        _holds[authId] = Hold({
            account: account,
            amount: amount,
            capturedTotal: 0,
            expiry: expiry,
            mcc: mcc,
            toleranceBps: policy.toleranceBps(mcc),
            status: HoldStatus.Active
        });

        emit Locked(authId, account, amount, expiry, mcc);
    }

    /// @notice Settle part or all of a hold to the settlement recipient.
    /// @dev Several captures may run against one hold, which is how a split
    /// shipment clears. The hold closes as soon as the authorized amount has
    /// been settled in full.
    ///
    /// Closing at the authorized amount rather than at the tolerance ceiling
    /// matters. A hold left open past full settlement keeps a claim on the
    /// account that `totalHeld` does not show, so `availableBalance` would
    /// report money as free while the delegate could still reach it, for as long
    /// as the hold lives. A tip arrives as one clearing above the authorized
    /// amount, not as a second message weeks later, and a merchant that really
    /// needs more sends an incremental authorization.
    function capture(bytes32 authId, uint256 amount) external onlyDelegate {
        if (amount == 0) revert ZeroAmount();
        Hold storage h = _holds[authId];
        if (h.status != HoldStatus.Active) revert HoldNotActive(authId, h.status);
        // forge-lint: disable-next-line(block-timestamp)
        if (block.timestamp > h.expiry) revert HoldExpired(authId);

        uint256 newTotal = h.capturedTotal + amount;
        uint256 ceiling = _applyTolerance(h.amount, h.toleranceBps);
        if (newTotal > ceiling) revert ExceedsCaptureTolerance(newTotal, ceiling);

        address account = h.account;

        // Release the part of this capture that the hold was actually reserving.
        // Anything above the authorized amount is the tolerance slice, and it has
        // to come out of money that is genuinely free.
        uint256 consumed = h.capturedTotal < h.amount ? h.capturedTotal : h.amount;
        uint256 stillHeld = h.amount - consumed;
        uint256 fromHeld = amount < stillHeld ? amount : stillHeld;
        uint256 heldAfter = totalHeld[account] - fromHeld;

        // Checking against the whole balance is not enough: a sibling hold on the
        // same account may be reserving part of it, and letting a tip adjustment
        // on one authorization eat another's reservation is how totalHeld ends up
        // larger than the balance backing it.
        uint256 spendable = balanceOf[account] - heldAfter;
        if (amount > spendable) revert InsufficientAvailable(amount, spendable);

        totalHeld[account] = heldAfter;
        balanceOf[account] -= amount;

        h.capturedTotal = newTotal;
        if (newTotal >= h.amount) {
            h.status = HoldStatus.Captured;
        }

        totalSettledOut += amount;
        token.safeTransfer(settlementRecipient, amount);
        emit Captured(authId, account, amount, newTotal);
    }

    /// @notice Close a hold and hand the unclaimed remainder back.
    function release(bytes32 authId) external onlyDelegate {
        Hold storage h = _holds[authId];
        if (h.status != HoldStatus.Active) revert HoldNotActive(authId, h.status);
        uint256 returned = _unwind(h);
        h.status = HoldStatus.Released;
        emit Released(authId, h.account, returned);
    }

    // ------------------------------------------------------- permissionless

    /// @notice Free an expired hold. Anyone may call this.
    /// @dev The escape hatch. If the switch goes offline holding a lock, the user
    /// does not have to wait for it to come back, and does not have to trust it
    /// to come back honest.
    function expire(bytes32 authId) external {
        Hold storage h = _holds[authId];
        if (h.status != HoldStatus.Active) revert HoldNotActive(authId, h.status);
        // forge-lint: disable-next-line(block-timestamp)
        if (block.timestamp <= h.expiry) revert HoldNotYetExpired(authId);
        uint256 returned = _unwind(h);
        h.status = HoldStatus.Expired;
        emit Expired(authId, h.account, returned);
    }

    // -------------------------------------------------------------- internal

    function _unwind(Hold storage h) private returns (uint256 returned) {
        uint256 consumed = h.capturedTotal < h.amount ? h.capturedTotal : h.amount;
        returned = h.amount - consumed;
        totalHeld[h.account] -= returned;
    }

    function _applyTolerance(uint256 amount, uint16 bps) private pure returns (uint256) {
        return (amount * (BPS + uint256(bps))) / BPS;
    }
}
