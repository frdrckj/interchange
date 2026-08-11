// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {MockUSDC} from "../src/mocks/MockUSDC.sol";
import {SettlementVault} from "../src/SettlementVault.sol";
import {SpendingPolicy} from "../src/SpendingPolicy.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {ISpendingPolicy} from "../src/interfaces/ISpendingPolicy.sol";

/// Shared setup. Amounts are in token units, which are six decimals, so
/// ONE_DOLLAR is 1e6 and a USD card amount of 1234 minor units becomes 12.34.
abstract contract BaseTest is Test {
    MockUSDC internal token;
    SpendingPolicy internal policy;
    SettlementVault internal vault;

    address internal delegate = makeAddr("delegate");
    address internal recipient = makeAddr("settlementRecipient");
    address internal policyOwner = makeAddr("policyOwner");
    address internal alice = makeAddr("alice");
    address internal bob = makeAddr("bob");

    uint256 internal constant ONE_DOLLAR = 1e6;

    // Matches config/mcc.toml.
    uint16 internal constant MCC_RESTAURANT = 5812;
    uint16 internal constant MCC_FUEL = 5541;
    uint16 internal constant MCC_HOTEL = 7011;
    uint16 internal constant MCC_PLAIN = 5999;

    function setUp() public virtual {
        token = new MockUSDC();
        policy = new SpendingPolicy(policyOwner);

        vm.startPrank(policyOwner);
        policy.setTolerance(MCC_RESTAURANT, 2000);
        policy.setTolerance(MCC_FUEL, 10000);
        policy.setTolerance(MCC_HOTEL, 1500);
        vm.stopPrank();

        vault = new SettlementVault(
            IERC20(address(token)), ISpendingPolicy(address(policy)), delegate, recipient
        );

        _fund(alice, 1000 * ONE_DOLLAR);
        _fund(bob, 1000 * ONE_DOLLAR);
    }

    function _fund(address who, uint256 amount) internal {
        token.mint(who, amount);
        vm.startPrank(who);
        token.approve(address(vault), type(uint256).max);
        vm.stopPrank();
    }

    function _deposit(address who, uint256 amount) internal {
        vm.prank(who);
        vault.deposit(amount);
    }

    function _lock(bytes32 authId, address who, uint256 amount, uint16 mcc) internal {
        vm.prank(delegate);
        vault.lock(authId, who, amount, uint64(block.timestamp + 7 days), mcc);
    }

    function _capture(bytes32 authId, uint256 amount) internal {
        vm.prank(delegate);
        vault.capture(authId, amount);
    }

    /// The same derivation the switch uses, so the two provably agree.
    function _authId(string memory rrn, string memory stan, string memory acquirer)
        internal
        pure
        returns (bytes32)
    {
        return keccak256(abi.encodePacked(rrn, stan, acquirer));
    }
}
