window.__FIXTURES__=window.__FIXTURES__||{};
window.__FIXTURES__["insufficient-funds"]={
  "version": 1,
  "scenario": "insufficient-funds",
  "recorded_at": "2026-08-11T12:34:56.000Z",
  "recorder_version": "interchange 0.1.0",
  "duration_ms": 252,
  "events": [
    {
      "seq": 0,
      "t_ms": 0,
      "wall": "2026-08-11T15:02:46.700Z",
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
        "scenario": "insufficient-funds",
        "spec_version": "iso8583-1987-ascii"
      }
    },
    {
      "seq": 1,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.701Z",
      "type": "iso.rx",
      "payload": {
        "byte_length": 172,
        "direction": "rx",
        "hex": "00aa303130303732334334343030303845303830303031353337383238322e2e2e2e2e30303035303030303030303030303030303035303030303831313135303234363838303531393135303234363038313133303132353939393035313632323331353838303531395445524d303030314d45524348414e543030303030303143414645204f4e204d41494e202020202020202020204a414b415254412020494420202020202020383430",
        "mti": "0100",
        "mti_label": "Authorization request",
        "redacted": [
          2
        ],
        "segments": [
          {
            "decoded": "170 bytes",
            "hex": "00aa",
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
            "decoded": "378282•••••0005",
            "format": "LLVAR n..19",
            "hex": "31353337383238322e2e2e2e2e30303035",
            "kind": "field",
            "label": "Primary account number",
            "length": 17,
            "offset": 22,
            "raw": "15378282.....0005"
          },
          {
            "de": 3,
            "decoded": "000000 (purchase)",
            "format": "n6",
            "hex": "303030303030",
            "kind": "field",
            "label": "Processing code",
            "length": 6,
            "offset": 39,
            "raw": "000000"
          },
          {
            "de": 4,
            "decoded": "50.00 USD",
            "format": "n12",
            "hex": "303030303030303035303030",
            "kind": "field",
            "label": "Amount transaction",
            "length": 12,
            "offset": 45,
            "raw": "000000005000"
          },
          {
            "de": 7,
            "decoded": "0811150246 (MMDDhhmmss UTC)",
            "format": "n10",
            "hex": "30383131313530323436",
            "kind": "field",
            "label": "Transmission date time",
            "length": 10,
            "offset": 57,
            "raw": "0811150246"
          },
          {
            "de": 11,
            "decoded": "880519",
            "format": "n6",
            "hex": "383830353139",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 67,
            "raw": "880519"
          },
          {
            "de": 12,
            "decoded": "150246",
            "format": "n6",
            "hex": "313530323436",
            "kind": "field",
            "label": "Local transaction time",
            "length": 6,
            "offset": 73,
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
            "offset": 79,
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
            "offset": 83,
            "raw": "3012"
          },
          {
            "de": 18,
            "decoded": "5999 (Other)",
            "format": "n4",
            "hex": "35393939",
            "kind": "field",
            "label": "Merchant category code",
            "length": 4,
            "offset": 87,
            "raw": "5999"
          },
          {
            "de": 22,
            "decoded": "051 (chip)",
            "format": "n3",
            "hex": "303531",
            "kind": "field",
            "label": "Pos entry mode",
            "length": 3,
            "offset": 91,
            "raw": "051"
          },
          {
            "de": 37,
            "decoded": "622315880519",
            "format": "an12",
            "hex": "363232333135383830353139",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 94,
            "raw": "622315880519"
          },
          {
            "de": 41,
            "decoded": "TERM0001",
            "format": "ans8",
            "hex": "5445524d30303031",
            "kind": "field",
            "label": "Card acceptor terminal id",
            "length": 8,
            "offset": 106,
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
            "offset": 114,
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
            "offset": 129,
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
            "offset": 169,
            "raw": "840"
          }
        ]
      }
    },
    {
      "seq": 2,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.701Z",
      "type": "auth.decision",
      "payload": {
        "account_id": "0x2222222222222222222222222222222222222222",
        "amount_minor": "5000",
        "auth_id": "0xb93f477851dc141c705575cd1ab383f586a69fccaf1e84f5013dd49978aac248",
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
            "detail": "available 10000000 < 50000000",
            "name": "sufficient_funds",
            "passed": false
          }
        ],
        "currency": 840,
        "currency_exponent": 2,
        "decision_us": 3,
        "mcc": 5999,
        "mcc_label": "Other",
        "outcome": "decline",
        "response_code": "51",
        "response_label": "Insufficient funds",
        "rrn": "622315880519",
        "stan": "880519"
      }
    },
    {
      "seq": 3,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.701Z",
      "type": "iso.tx",
      "payload": {
        "byte_length": 52,
        "direction": "tx",
        "hex": "00323031313030323230303030303041303030303030303831313132333435363838303531393632323331353838303531393531",
        "mti": "0110",
        "mti_label": "Authorization response",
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
            "decoded": "880519",
            "format": "n6",
            "hex": "383830353139",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 32,
            "raw": "880519"
          },
          {
            "de": 37,
            "decoded": "622315880519",
            "format": "an12",
            "hex": "363232333135383830353139",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 38,
            "raw": "622315880519"
          },
          {
            "de": 39,
            "decoded": "51 (Insufficient funds)",
            "format": "an2",
            "hex": "3531",
            "kind": "field",
            "label": "Response code",
            "length": 2,
            "offset": 50,
            "raw": "51"
          }
        ]
      }
    },
    {
      "seq": 4,
      "t_ms": 253,
      "wall": "2026-08-11T15:02:46.953Z",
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
