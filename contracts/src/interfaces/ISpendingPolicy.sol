// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

interface ISpendingPolicy {
    /// @notice How far above the authorized amount this merchant category may
    /// clear, in basis points. Zero for anything not explicitly listed.
    function toleranceBps(uint16 mcc) external view returns (uint16);
}
