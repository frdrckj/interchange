// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {ISpendingPolicy} from "./interfaces/ISpendingPolicy.sol";

/// @notice Merchant category tolerances, the onchain half of config/mcc.toml.
///
/// A restaurant adds a tip after the card has left the terminal and a fuel pump
/// pre-authorizes a nominal amount then bills the real one. The vault needs to
/// allow that without allowing a merchant to clear an arbitrary multiple of what
/// the cardholder approved, so the setter has a hard ceiling that the owner
/// cannot raise.
contract SpendingPolicy is ISpendingPolicy {
    /// @dev A hundred percent over is already generous. This bound is why a
    /// compromised policy owner cannot authorize unbounded over-capture.
    uint16 public constant MAX_TOLERANCE_BPS = 10_000;

    address public owner;

    struct Tolerance {
        bool set;
        uint16 bps;
    }

    mapping(uint16 mcc => Tolerance) private _tolerance;

    event ToleranceSet(uint16 indexed mcc, uint16 bps);
    event OwnerChanged(address indexed from, address indexed to);

    error NotOwner();
    error ToleranceTooHigh(uint16 bps);
    error ZeroAddress();

    constructor(address owner_) {
        if (owner_ == address(0)) revert ZeroAddress();
        owner = owner_;
    }

    modifier onlyOwner() {
        if (msg.sender != owner) revert NotOwner();
        _;
    }

    function setTolerance(uint16 mcc, uint16 bps) external onlyOwner {
        if (bps > MAX_TOLERANCE_BPS) revert ToleranceTooHigh(bps);
        _tolerance[mcc] = Tolerance({set: true, bps: bps});
        emit ToleranceSet(mcc, bps);
    }

    function transferOwnership(address to) external onlyOwner {
        if (to == address(0)) revert ZeroAddress();
        emit OwnerChanged(owner, to);
        owner = to;
    }

    /// @inheritdoc ISpendingPolicy
    function toleranceBps(uint16 mcc) external view returns (uint16) {
        Tolerance memory t = _tolerance[mcc];
        return t.set ? t.bps : 0;
    }
}
