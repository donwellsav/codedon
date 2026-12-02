# Scrap provenance: craft-mcp-server — How each app becomes an MCP server

Copied from storytold/craft-libs @ 2c81ed850319ef3504ce56d82379b346522af18e
Original paths: crates/mcp-server
License: MIT OR Apache-2.0

How each app becomes an MCP server: one tool per registered command, JSON-RPC over stdio, tool schemas and argument validation, and refusal to start without explicit automation roots.

MCP over stdio with one tool per registered command; refuses to start without automation roots. Pair with craft-control-protocol.
