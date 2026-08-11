// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {ERC20} from "@openzeppelin/contracts/token/ERC20/ERC20.sol";

/// @notice Six decimals, like the stablecoin this stands in for.
/// @dev The decimal count is the point. Card amounts arrive in the minor units
/// of their own currency, which is two places for USD and zero for JPY, so
/// settling against a six decimal token means every amount goes through a real
/// conversion. An 18 decimal token would let a wrong exponent look plausible.
contract MockUSDC is ERC20 {
    constructor() ERC20("Mock USD Coin", "USDC") {}

    function decimals() public pure override returns (uint8) {
        return 6;
    }

    function mint(address to, uint256 amount) external {
        _mint(to, amount);
    }
}
