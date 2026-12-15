from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.snmp_destination_input import SnmpDestinationInput
from ...models.snmp_destination_view import SnmpDestinationView
from typing import cast



def _get_kwargs(
    *,
    body: SnmpDestinationInput,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/snmp/destinations",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SnmpDestinationView:
    if response.status_code == 201:
        response_201 = SnmpDestinationView.from_dict(response.json())



        return response_201

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SnmpDestinationView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SnmpDestinationInput,

) -> Response[ErrorResponse | SnmpDestinationView]:
    """ POST /system/snmp/destinations — a new destination.

    Args:
        body (SnmpDestinationInput): A destination to keep. Secrets absent or null keep the ones
            there are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SnmpDestinationView]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: SnmpDestinationInput,

) -> ErrorResponse | SnmpDestinationView | None:
    """ POST /system/snmp/destinations — a new destination.

    Args:
        body (SnmpDestinationInput): A destination to keep. Secrets absent or null keep the ones
            there are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SnmpDestinationView
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SnmpDestinationInput,

) -> Response[ErrorResponse | SnmpDestinationView]:
    """ POST /system/snmp/destinations — a new destination.

    Args:
        body (SnmpDestinationInput): A destination to keep. Secrets absent or null keep the ones
            there are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SnmpDestinationView]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: SnmpDestinationInput,

) -> ErrorResponse | SnmpDestinationView | None:
    """ POST /system/snmp/destinations — a new destination.

    Args:
        body (SnmpDestinationInput): A destination to keep. Secrets absent or null keep the ones
            there are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SnmpDestinationView
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
