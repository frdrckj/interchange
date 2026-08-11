window.__FIXTURES__=window.__FIXTURES__||{};
window.__FIXTURES__["duplicate-rrn"]={
  "version": 1,
  "scenario": "duplicate-rrn",
  "recorded_at": "2026-08-11T12:34:56.000Z",
  "recorder_version": "interchange 0.1.0",
  "duration_ms": 255,
  "events": [
    {
      "seq": 0,
      "t_ms": 1,
      "wall": "2026-08-11T15:02:46.958Z",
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
        "scenario": "duplicate-rrn",
        "spec_version": "iso8583-1987-ascii"
      }
    },
    {
      "seq": 1,
      "t_ms": 3,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "iso.rx",
      "payload": {
        "byte_length": 173,
        "direction": "rx",
        "hex": "00ab303130303732334334343030303845303830303031363431313131312e2e2e2e2e2e31313131303030303030303030303030303030313030303831313135303234363838303532303135303234363038313133303132353939393035313632323331353838303532305445524d303030314d45524348414e543030303030303143414645204f4e204d41494e202020202020202020204a414b415254412020494420202020202020383430",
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
            "decoded": "1.00 USD",
            "format": "n12",
            "hex": "303030303030303030313030",
            "kind": "field",
            "label": "Amount transaction",
            "length": 12,
            "offset": 46,
            "raw": "000000000100"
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
            "decoded": "880520",
            "format": "n6",
            "hex": "383830353230",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 68,
            "raw": "880520"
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
            "decoded": "5999 (Other)",
            "format": "n4",
            "hex": "35393939",
            "kind": "field",
            "label": "Merchant category code",
            "length": 4,
            "offset": 88,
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
            "offset": 92,
            "raw": "051"
          },
          {
            "de": 37,
            "decoded": "622315880520",
            "format": "an12",
            "hex": "363232333135383830353230",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 95,
            "raw": "622315880520"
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
      "t_ms": 3,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "auth.decision",
      "payload": {
        "account_id": "0x1111111111111111111111111111111111111111",
        "amount_minor": "100",
        "auth_code": "HQSB6K",
        "auth_id": "0xf761f8ca92c070903a5bfd09fe97364517383de077357c1587cdb98913b80871",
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
            "detail": "available 5000000000 >= 1000000",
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
        "decision_us": 56,
        "mcc": 5999,
        "mcc_label": "Other",
        "outcome": "approve",
        "response_code": "00",
        "response_label": "Approved",
        "rrn": "622315880520",
        "stan": "880520"
      }
    },
    {
      "seq": 3,
      "t_ms": 3,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "iso.tx",
      "payload": {
        "byte_length": 79,
        "direction": "tx",
        "hex": "004d3031313030323338303030303045383038303030303831313132333435363838303532303135303234363038313136323233313538383035323048515342364b30305445524d30303031383430",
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
            "decoded": "880520",
            "format": "n6",
            "hex": "383830353230",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 32,
            "raw": "880520"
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
            "decoded": "622315880520",
            "format": "an12",
            "hex": "363232333135383830353230",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 48,
            "raw": "622315880520"
          },
          {
            "de": 38,
            "decoded": "HQSB6K",
            "format": "an6",
            "hex": "48515342364b",
            "kind": "field",
            "label": "Authorization id response",
            "length": 6,
            "offset": 60,
            "raw": "HQSB6K"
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
      "t_ms": 3,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "chain.submitted",
      "payload": {
        "args": {
          "account": "0x1111111111111111111111111111111111111111",
          "amount_token": "1000000",
          "mcc": 5999
        },
        "auth_id": "0xf761f8ca92c070903a5bfd09fe97364517383de077357c1587cdb98913b80871",
        "call": "lock",
        "nonce": null,
        "tx_hash": null
      }
    },
    {
      "seq": 5,
      "t_ms": 4,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "chain.confirmed",
      "payload": {
        "auth_id": "0xf761f8ca92c070903a5bfd09fe97364517383de077357c1587cdb98913b80871",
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
      "t_ms": 4,
      "wall": "2026-08-11T15:02:46.960Z",
      "type": "hold.state",
      "payload": {
        "amount_minor": "100",
        "auth_id": "0xf761f8ca92c070903a5bfd09fe97364517383de077357c1587cdb98913b80871",
        "captured_total_minor": "0",
        "expiry": 1787056496,
        "max_capturable_minor": "100",
        "mcc": 5999,
        "status": "active",
        "tolerance_bps": 0
      }
    },
    {
      "seq": 7,
      "t_ms": 4,
      "wall": "2026-08-11T15:02:46.961Z",
      "type": "iso.rx",
      "payload": {
        "byte_length": 173,
        "direction": "rx",
        "hex": "00ab303130303732334334343030303845303830303031363431313131312e2e2e2e2e2e31313131303030303030303030303030303030313030303831313135303234363838303532303135303234363038313133303132353939393035313632323331353838303532305445524d303030314d45524348414e543030303030303143414645204f4e204d41494e202020202020202020204a414b415254412020494420202020202020383430",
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
            "decoded": "1.00 USD",
            "format": "n12",
            "hex": "303030303030303030313030",
            "kind": "field",
            "label": "Amount transaction",
            "length": 12,
            "offset": 46,
            "raw": "000000000100"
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
            "decoded": "880520",
            "format": "n6",
            "hex": "383830353230",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 68,
            "raw": "880520"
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
            "decoded": "5999 (Other)",
            "format": "n4",
            "hex": "35393939",
            "kind": "field",
            "label": "Merchant category code",
            "length": 4,
            "offset": 88,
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
            "offset": 92,
            "raw": "051"
          },
          {
            "de": 37,
            "decoded": "622315880520",
            "format": "an12",
            "hex": "363232333135383830353230",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 95,
            "raw": "622315880520"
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
      "seq": 8,
      "t_ms": 4,
      "wall": "2026-08-11T15:02:46.961Z",
      "type": "auth.decision",
      "payload": {
        "account_id": "0x1111111111111111111111111111111111111111",
        "amount_minor": "100",
        "auth_code": "0GHVAP",
        "auth_id": "0xf761f8ca92c070903a5bfd09fe97364517383de077357c1587cdb98913b80871",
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
            "detail": "available 4999000000 >= 1000000",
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
        "decision_us": 107,
        "mcc": 5999,
        "mcc_label": "Other",
        "outcome": "approve",
        "response_code": "00",
        "response_label": "Approved",
        "rrn": "622315880520",
        "stan": "880520"
      }
    },
    {
      "seq": 9,
      "t_ms": 4,
      "wall": "2026-08-11T15:02:46.961Z",
      "type": "iso.tx",
      "payload": {
        "byte_length": 52,
        "direction": "tx",
        "hex": "00323031313030323230303030303041303030303030303831313132333435363838303532303632323331353838303532303132",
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
            "decoded": "880520",
            "format": "n6",
            "hex": "383830353230",
            "kind": "field",
            "label": "Stan",
            "length": 6,
            "offset": 32,
            "raw": "880520"
          },
          {
            "de": 37,
            "decoded": "622315880520",
            "format": "an12",
            "hex": "363232333135383830353230",
            "kind": "field",
            "label": "Retrieval reference number",
            "length": 12,
            "offset": 38,
            "raw": "622315880520"
          },
          {
            "de": 39,
            "decoded": "12 (Invalid transaction)",
            "format": "an2",
            "hex": "3132",
            "kind": "field",
            "label": "Response code",
            "length": 2,
            "offset": 50,
            "raw": "12"
          }
        ]
      }
    },
    {
      "seq": 10,
      "t_ms": 257,
      "wall": "2026-08-11T15:02:47.213Z",
      "type": "vault.state",
      "payload": {
        "accounts": [
          {
            "available_minor": "500000",
            "balance_minor": "500100",
            "held_minor": "100",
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
        "total_held_minor": "100"
      }
    }
  ]
};
