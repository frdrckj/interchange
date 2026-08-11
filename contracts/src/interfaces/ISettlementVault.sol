// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

enum HoldStatus {
    None,
    Active,
    Captured,
    Released,
    Expired
}

struct Hold {
    address account;
    uint256 amount;
    uint256 capturedTotal;
    uint64 expiry;
    uint16 mcc;
    HoldStatus status;
}

interface ISettlementVault {
    // user
    function deposit(uint256 amount) external;
    function withdraw(uint256 amount) external;
    function availableBalance(address account) external view returns (uint256);

    // delegate, which is the switch
    function lock(bytes32 authId, address account, uint256 amount, uint64 expiry, uint16 mcc)
        external;
    function capture(bytes32 authId, uint256 amount) external;
    function release(bytes32 authId) external;

    // anyone, once the hold has expired
    function expire(bytes32 authId) external;
}
