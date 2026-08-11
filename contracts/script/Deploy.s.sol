// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Script, console} from "forge-std/Script.sol";
import {MockUSDC} from "../src/mocks/MockUSDC.sol";
import {SettlementVault} from "../src/SettlementVault.sol";
import {SpendingPolicy} from "../src/SpendingPolicy.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {ISpendingPolicy} from "../src/interfaces/ISpendingPolicy.sol";

/// Deploys the whole thing to a local Anvil and seeds the MCC tolerances so the
/// contract agrees with config/mcc.toml. Anvil only: there is no network
/// selection here and there should not be.
contract Deploy is Script {
    function run() external {
        address delegate = vm.envAddress("INTERCHANGE_DELEGATE");
        address recipient = vm.envAddress("INTERCHANGE_SETTLEMENT_RECIPIENT");

        vm.startBroadcast();

        MockUSDC token = new MockUSDC();
        SpendingPolicy policy = new SpendingPolicy(msg.sender);

        // Same numbers as config/mcc.toml. The switch declines above tolerance
        // before it ever submits, so this is the backstop rather than the gate.
        policy.setTolerance(5812, 2000);
        policy.setTolerance(5813, 2000);
        policy.setTolerance(5814, 2000);
        policy.setTolerance(5541, 10000);
        policy.setTolerance(5542, 10000);
        policy.setTolerance(7011, 1500);
        policy.setTolerance(7512, 1500);

        SettlementVault vault = new SettlementVault(
            IERC20(address(token)), ISpendingPolicy(address(policy)), delegate, recipient
        );

        vm.stopBroadcast();

        console.log("MockUSDC        ", address(token));
        console.log("SpendingPolicy  ", address(policy));
        console.log("SettlementVault ", address(vault));
        console.log("delegate        ", delegate);
        console.log("recipient       ", recipient);
    }
}
