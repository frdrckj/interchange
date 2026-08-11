window.__FIXTURES__=window.__FIXTURES__||{};
window.__FIXTURES__["tip-adjust"]={
  "version": 1,
  "scenario": "tip-adjust",
  "recorded_at": "2026-08-11T12:34:56.000Z",
  "recorder_version": "interchange 0.1.0",
  "duration_ms": 253,
  "events": [
    {
      "seq": 0,
      "t_ms": 0,
      "wall": "2026-08-11T15:02:46.444Z",
      "type": "session.hello",
      "payload": {
        "accounts": [
          {
            "address": "0x1111111111111111111111111111111111111111",
            "available_minor": "500000",
            "balance_minor": "500000",
            "currency": 840,
            "currency_exponent": 2,
            "held_minor": "0",
            "id": "acct_01",
            "pan_masked": "411111••••••1111"
          },
          {
            "address": "0x2222222222222222222222222222222222222222",
            "available_minor": "1000",
            "balance_minor": "1000",
            "currency": 840,
            "currency_exponent": 2,
            "held_minor": "0",
            "id": "acct_02",
            "pan_masked": "378282•••••0005"
          }
        ],
        "chain": {
          "block": 100,
          "chain_id": 31337,
          "delegate": "0x8888888888888888888888888888888888888888",
          "settlement_recipient": "0x9999999999999999999999999999999999999999",
          "vault": "0x7777777777777777777777777777777777777777"
        },
        "mode": "recorded",
        "scenario": "tip-adjust",
        "spec_version": "iso8583-1987-ascii"
      }
    },
    {
      "seq": 1,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "iso.rx",
      "payload": {
        "byte_length": 173,
        "direction": "rx",
        "hex": "00ab303130303732334334343030303845303830303031363431313131312e2e2e2e2e2e31313131303030303030303030303030303031303030303831313135303234363838303531373135303234363038313133303132353831323035313632323331353838303531375445524d303030314d45524348414e543030303030303143414645204f4e204d41494e202020202020202020204a414b415254412020494420202020202020383430",
        "mti": "0100",
        "mti_label": "Authorization request",
        "redacted": [
          2
        ],
        "segments": [
          {
            "decoded": "171 bytes",
            "hex": "00ab",
            "kind": "length_header",
            "label": "Length header",
            "length": 2,
            "offset": 0
          },
          {
            "decoded": "0100 Authorization request",
            "hex": "30313030",
            "kind": "mti",
            "label": "MTI",
            "length": 4,
            "offset": 2,
            "raw": "0100"
          },
          {
            "bits_set": [
              2,
              3,
              4,
              7,
              11,
              12,
              13,
              14,
              18,
              22,
              37,
              41,
              42,
              43,
              49
            ],
            "decoded": "DE 2, 3, 4, 7, 11, 12, 13, 14, 18, 22, 37, 41, 42, 43, 49",
            "hex": "37323343343430303038453038303030",
            "kind": "primary_bitmap",
            "label": "Primary bitmap",
            "length": 16,
            "offset": 6,
            "raw": "723C440008E08000"
          },
          {
            "de": 2,
            "decoded": "411111••••••1111",
            "format": "LLVAR n..19",
            "hex": "31363431313131312e2e2e2e2e2e31313131",
            "kind": "field",
            "label": "Primary account number",
            "length": 18,
            "offset": 22,
            "raw": "16411111......1111"
          },
          {
            "de": 3,
            "decoded": "000000 (purchase)",
            "format": "n6",
            "hex": "303030303030",
            "kind": "field",
            "label": "Processing code",
            "length": 6,
            "offset": 40,
            "raw": "000000"
          },
          {
            "de": 4,
            "decoded": "10.00 USD",
            "format": "n12",
            "hex": "303030303030303031303030",
            "kind": "field",
            "label": "Amount transaction",
            "length": 12,
            "offset": 46,
            "raw": "000000001000"
          },
          {
            "de": 7,
            "decoded": "0811150246 (MMDDhhmmss UTC)",
            "format": "n10",
            "hex": "30383131313530323436",
            "kind": "field",
            "label": "Transmission date time",
            "length": 10,
            "offset": 58,
            "raw": "0811150246"
          },
          {
            "de": 11,
            "decoded": "880517",
            "format": "n6",
            "hex": "383830353137",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 68,
            "raw": "880517"
          },
          {
            "de": 12,
            "decoded": "150246",
            "format": "n6",
            "hex": "313530323436",
            "kind": "field",
            "label": "Local transaction time",
            "length": 6,
            "offset": 74,
            "raw": "150246"
          },
          {
            "de": 13,
            "decoded": "0811",
            "format": "n4",
            "hex": "30383131",
            "kind": "field",
            "label": "Local transaction date",
            "length": 4,
            "offset": 80,
            "raw": "0811"
          },
          {
            "de": 14,
            "decoded": "3012 (YYMM)",
            "format": "n4",
            "hex": "33303132",
            "kind": "field",
            "label": "Expiration date",
            "length": 4,
            "offset": 84,
            "raw": "3012"
          },
          {
            "de": 18,
            "decoded": "5812 (Eating places, restaurants)",
            "format": "n4",
            "hex": "35383132",
            "kind": "field",
            "label": "Merchant category code",
            "length": 4,
            "offset": 88,
            "raw": "5812"
          },
          {
            "de": 22,
            "decoded": "051 (chip)",
            "format": "n3",
            "hex": "303531",
            "kind": "field",
            "label": "Pos entry mode",
            "length": 3,
            "offset": 92,
            "raw": "051"
          },
          {
            "de": 37,
            "decoded": "622315880517",
            "format": "an12",
            "hex": "363232333135383830353137",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 95,
            "raw": "622315880517"
          },
          {
            "de": 41,
            "decoded": "TERM0001",
            "format": "ans8",
            "hex": "5445524d30303031",
            "kind": "field",
            "label": "Card acceptor terminal id",
            "length": 8,
            "offset": 107,
            "raw": "TERM0001"
          },
          {
            "de": 42,
            "decoded": "MERCHANT0000001",
            "format": "ans15",
            "hex": "4d45524348414e5430303030303031",
            "kind": "field",
            "label": "Card acceptor id code",
            "length": 15,
            "offset": 115,
            "raw": "MERCHANT0000001"
          },
          {
            "de": 43,
            "decoded": "CAFE ON MAIN          JAKARTA  ID       ",
            "format": "ans40",
            "hex": "43414645204f4e204d41494e202020202020202020204a414b415254412020494420202020202020",
            "kind": "field",
            "label": "Card acceptor name location",
            "length": 40,
            "offset": 130,
            "raw": "CAFE ON MAIN          JAKARTA  ID       "
          },
          {
            "de": 49,
            "decoded": "840 (USD)",
            "format": "n3",
            "hex": "383430",
            "kind": "field",
            "label": "Currency code transaction",
            "length": 3,
            "offset": 170,
            "raw": "840"
          }
        ]
      }
    },
    {
      "seq": 2,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "auth.decision",
      "payload": {
        "account_id": "0x1111111111111111111111111111111111111111",
        "amount_minor": "1000",
        "auth_code": "GPG1EP",
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "balance_cache_age_blocks": 0,
        "checks": [
          {
            "detail": "expires 3012",
            "name": "card_expiry",
            "passed": true
          },
          {
            "detail": null,
            "name": "mcc_allowed",
            "passed": true
          },
          {
            "detail": "0 of 20 in window",
            "name": "velocity",
            "passed": true
          },
          {
            "detail": "spent 0 of 500000",
            "name": "daily_limit",
            "passed": true
          },
          {
            "detail": null,
            "name": "currency_known",
            "passed": true
          },
          {
            "detail": "available 5000000000 >= 10000000",
            "name": "sufficient_funds",
            "passed": true
          },
          {
            "detail": "0 blocks stale, limit 50",
            "name": "cache_freshness",
            "passed": true
          }
        ],
        "currency": 840,
        "currency_exponent": 2,
        "decision_us": 15,
        "mcc": 5812,
        "mcc_label": "Eating places, restaurants",
        "outcome": "approve",
        "response_code": "00",
        "response_label": "Approved",
        "rrn": "622315880517",
        "stan": "880517"
      }
    },
    {
      "seq": 3,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "iso.tx",
      "payload": {
        "byte_length": 79,
        "direction": "tx",
        "hex": "004d3031313030323338303030303045383038303030303831313132333435363838303531373135303234363038313136323233313538383035313747504731455030305445524d30303031383430",
        "mti": "0110",
        "mti_label": "Authorization response",
        "redacted": [],
        "segments": [
          {
            "decoded": "77 bytes",
            "hex": "004d",
            "kind": "length_header",
            "label": "Length header",
            "length": 2,
            "offset": 0
          },
          {
            "decoded": "0110 Authorization response",
            "hex": "30313130",
            "kind": "mti",
            "label": "MTI",
            "length": 4,
            "offset": 2,
            "raw": "0110"
          },
          {
            "bits_set": [
              7,
              11,
              12,
              13,
              37,
              38,
              39,
              41,
              49
            ],
            "decoded": "DE 7, 11, 12, 13, 37, 38, 39, 41, 49",
            "hex": "30323338303030303045383038303030",
            "kind": "primary_bitmap",
            "label": "Primary bitmap",
            "length": 16,
            "offset": 6,
            "raw": "023800000E808000"
          },
          {
            "de": 7,
            "decoded": "0811123456 (MMDDhhmmss UTC)",
            "format": "n10",
            "hex": "30383131313233343536",
            "kind": "field",
            "label": "Transmission date time",
            "length": 10,
            "offset": 22,
            "raw": "0811123456"
          },
          {
            "de": 11,
            "decoded": "880517",
            "format": "n6",
            "hex": "383830353137",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 32,
            "raw": "880517"
          },
          {
            "de": 12,
            "decoded": "150246",
            "format": "n6",
            "hex": "313530323436",
            "kind": "field",
            "label": "Local transaction time",
            "length": 6,
            "offset": 38,
            "raw": "150246"
          },
          {
            "de": 13,
            "decoded": "0811",
            "format": "n4",
            "hex": "30383131",
            "kind": "field",
            "label": "Local transaction date",
            "length": 4,
            "offset": 44,
            "raw": "0811"
          },
          {
            "de": 37,
            "decoded": "622315880517",
            "format": "an12",
            "hex": "363232333135383830353137",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 48,
            "raw": "622315880517"
          },
          {
            "de": 38,
            "decoded": "GPG1EP",
            "format": "an6",
            "hex": "475047314550",
            "kind": "field",
            "label": "Authorization id response",
            "length": 6,
            "offset": 60,
            "raw": "GPG1EP"
          },
          {
            "de": 39,
            "decoded": "00 (Approved)",
            "format": "an2",
            "hex": "3030",
            "kind": "field",
            "label": "Response code",
            "length": 2,
            "offset": 66,
            "raw": "00"
          },
          {
            "de": 41,
            "decoded": "TERM0001",
            "format": "ans8",
            "hex": "5445524d30303031",
            "kind": "field",
            "label": "Card acceptor terminal id",
            "length": 8,
            "offset": 68,
            "raw": "TERM0001"
          },
          {
            "de": 49,
            "decoded": "840 (USD)",
            "format": "n3",
            "hex": "383430",
            "kind": "field",
            "label": "Currency code transaction",
            "length": 3,
            "offset": 76,
            "raw": "840"
          }
        ]
      }
    },
    {
      "seq": 4,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "chain.submitted",
      "payload": {
        "args": {
          "account": "0x1111111111111111111111111111111111111111",
          "amount_token": "10000000",
          "mcc": 5812
        },
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "call": "lock",
        "nonce": null,
        "tx_hash": null
      }
    },
    {
      "seq": 5,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "chain.confirmed",
      "payload": {
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "block": 100,
        "call": "lock",
        "gas_used": null,
        "latency_ms": 0,
        "logs": [],
        "tx_hash": "0x0000000000000000000000000000000000000000000000000000000000000001"
      }
    },
    {
      "seq": 6,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.445Z",
      "type": "hold.state",
      "payload": {
        "amount_minor": "1000",
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "captured_total_minor": "0",
        "expiry": 1787056496,
        "max_capturable_minor": "1200",
        "mcc": 5812,
        "status": "active",
        "tolerance_bps": 2000
      }
    },
    {
      "seq": 7,
      "t_ms": 2,
      "wall": "2026-08-11T15:02:46.446Z",
      "type": "iso.rx",
      "payload": {
        "byte_length": 101,
        "direction": "rx",
        "hex": "0063303232303732323034303030303838303830303031363431313131312e2e2e2e2e2e3131313130303030303030303030303030303131383030383131313530323436383830353138353831323632323331353838303531375445524d30303031383430",
        "mti": "0220",
        "mti_label": "Presentment",
        "redacted": [
          2
        ],
        "segments": [
          {
            "decoded": "99 bytes",
            "hex": "0063",
            "kind": "length_header",
            "label": "Length header",
            "length": 2,
            "offset": 0
          },
          {
            "decoded": "0220 Presentment",
            "hex": "30323230",
            "kind": "mti",
            "label": "MTI",
            "length": 4,
            "offset": 2,
            "raw": "0220"
          },
          {
            "bits_set": [
              2,
              3,
              4,
              7,
              11,
              18,
              37,
              41,
              49
            ],
            "decoded": "DE 2, 3, 4, 7, 11, 18, 37, 41, 49",
            "hex": "37323230343030303038383038303030",
            "kind": "primary_bitmap",
            "label": "Primary bitmap",
            "length": 16,
            "offset": 6,
            "raw": "7220400008808000"
          },
          {
            "de": 2,
            "decoded": "411111••••••1111",
            "format": "LLVAR n..19",
            "hex": "31363431313131312e2e2e2e2e2e31313131",
            "kind": "field",
            "label": "Primary account number",
            "length": 18,
            "offset": 22,
            "raw": "16411111......1111"
          },
          {
            "de": 3,
            "decoded": "000000 (purchase)",
            "format": "n6",
            "hex": "303030303030",
            "kind": "field",
            "label": "Processing code",
            "length": 6,
            "offset": 40,
            "raw": "000000"
          },
          {
            "de": 4,
            "decoded": "11.80 USD",
            "format": "n12",
            "hex": "303030303030303031313830",
            "kind": "field",
            "label": "Amount transaction",
            "length": 12,
            "offset": 46,
            "raw": "000000001180"
          },
          {
            "de": 7,
            "decoded": "0811150246 (MMDDhhmmss UTC)",
            "format": "n10",
            "hex": "30383131313530323436",
            "kind": "field",
            "label": "Transmission date time",
            "length": 10,
            "offset": 58,
            "raw": "0811150246"
          },
          {
            "de": 11,
            "decoded": "880518",
            "format": "n6",
            "hex": "383830353138",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 68,
            "raw": "880518"
          },
          {
            "de": 18,
            "decoded": "5812 (Eating places, restaurants)",
            "format": "n4",
            "hex": "35383132",
            "kind": "field",
            "label": "Merchant category code",
            "length": 4,
            "offset": 74,
            "raw": "5812"
          },
          {
            "de": 37,
            "decoded": "622315880517",
            "format": "an12",
            "hex": "363232333135383830353137",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 78,
            "raw": "622315880517"
          },
          {
            "de": 41,
            "decoded": "TERM0001",
            "format": "ans8",
            "hex": "5445524d30303031",
            "kind": "field",
            "label": "Card acceptor terminal id",
            "length": 8,
            "offset": 90,
            "raw": "TERM0001"
          },
          {
            "de": 49,
            "decoded": "840 (USD)",
            "format": "n3",
            "hex": "383430",
            "kind": "field",
            "label": "Currency code transaction",
            "length": 3,
            "offset": 98,
            "raw": "840"
          }
        ]
      }
    },
    {
      "seq": 8,
      "t_ms": 2,
      "wall": "2026-08-11T15:02:46.446Z",
      "type": "iso.tx",
      "payload": {
        "byte_length": 52,
        "direction": "tx",
        "hex": "00323032333030323230303030303041303030303030303831313132333435363838303531383632323331353838303531373030",
        "mti": "0230",
        "mti_label": "Presentment response",
        "redacted": [],
        "segments": [
          {
            "decoded": "50 bytes",
            "hex": "0032",
            "kind": "length_header",
            "label": "Length header",
            "length": 2,
            "offset": 0
          },
          {
            "decoded": "0230 Presentment response",
            "hex": "30323330",
            "kind": "mti",
            "label": "MTI",
            "length": 4,
            "offset": 2,
            "raw": "0230"
          },
          {
            "bits_set": [
              7,
              11,
              37,
              39
            ],
            "decoded": "DE 7, 11, 37, 39",
            "hex": "30323230303030303041303030303030",
            "kind": "primary_bitmap",
            "label": "Primary bitmap",
            "length": 16,
            "offset": 6,
            "raw": "022000000A000000"
          },
          {
            "de": 7,
            "decoded": "0811123456 (MMDDhhmmss UTC)",
            "format": "n10",
            "hex": "30383131313233343536",
            "kind": "field",
            "label": "Transmission date time",
            "length": 10,
            "offset": 22,
            "raw": "0811123456"
          },
          {
            "de": 11,
            "decoded": "880518",
            "format": "n6",
            "hex": "383830353138",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 32,
            "raw": "880518"
          },
          {
            "de": 37,
            "decoded": "622315880517",
            "format": "an12",
            "hex": "363232333135383830353137",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 38,
            "raw": "622315880517"
          },
          {
            "de": 39,
            "decoded": "00 (Approved)",
            "format": "an2",
            "hex": "3030",
            "kind": "field",
            "label": "Response code",
            "length": 2,
            "offset": 50,
            "raw": "00"
          }
        ]
      }
    },
    {
      "seq": 9,
      "t_ms": 2,
      "wall": "2026-08-11T15:02:46.446Z",
      "type": "chain.submitted",
      "payload": {
        "args": {
          "amount_token": "11800000",
          "closes": true
        },
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "call": "capture",
        "nonce": null,
        "tx_hash": null
      }
    },
    {
      "seq": 10,
      "t_ms": 2,
      "wall": "2026-08-11T15:02:46.446Z",
      "type": "chain.confirmed",
      "payload": {
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "block": 100,
        "call": "capture",
        "gas_used": null,
        "latency_ms": 0,
        "logs": [],
        "tx_hash": "0x0000000000000000000000000000000000000000000000000000000000000002"
      }
    },
    {
      "seq": 11,
      "t_ms": 2,
      "wall": "2026-08-11T15:02:46.446Z",
      "type": "hold.state",
      "payload": {
        "amount_minor": "1000",
        "auth_id": "0xfe750fe9c29df94e604ec3605b5c8041dcb48031ac0b1ac62c3a2c3352f07fab",
        "captured_total_minor": "1180",
        "expiry": 1787056496,
        "max_capturable_minor": "1200",
        "mcc": 5812,
        "status": "captured",
        "tolerance_bps": 2000
      }
    },
    {
      "seq": 12,
      "t_ms": 254,
      "wall": "2026-08-11T15:02:46.698Z",
      "type": "vault.state",
      "payload": {
        "accounts": [
          {
            "available_minor": "500000",
            "balance_minor": "500000",
            "held_minor": "0",
            "id": "acct_01"
          },
          {
            "available_minor": "1000",
            "balance_minor": "1000",
            "held_minor": "0",
            "id": "acct_02"
          }
        ],
        "block": 100,
        "settlement_recipient_minor": "0",
        "total_held_minor": "0"
      }
    }
  ]
};
