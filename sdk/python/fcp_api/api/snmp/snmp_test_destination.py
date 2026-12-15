from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.snmp_test_result import SnmpTestResult
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    id: str,
    *,
    node: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["node"] = node


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/snmp/destinations/{id}/test".format(id=quote(str(id), safe=""),),
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SnmpTestResult:
    if response.status_code == 200:
        response_200 = SnmpTestResult.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SnmpTestResult]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    node: str | Unset = UNSET,

) -> Response[ErrorResponse | SnmpTestResult]:
    """ POST /system/snmp/destinations/{id}/test — send `fcpTestTrap` to the
    destination from this admin, as a trap or an inform as it is set.

    Args:
        id (str):
        node (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SnmpTestResult]
     """


    kwargs = _get_kwargs(
        id=id,
node=node,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    node: str | Unset = UNSET,

) -> ErrorResponse | SnmpTestResult | None:
    """ POST /system/snmp/destinations/{id}/test — send `fcpTestTrap` to the
    destination from this admin, as a trap or an inform as it is set.

    Args:
        id (str):
        node (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SnmpTestResult
     """


    return sync_detailed(
        id=id,
client=client,
node=node,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    node: str | Unset = UNSET,

) -> Response[ErrorResponse | SnmpTestResult]:
    """ POST /system/snmp/destinations/{id}/test — send `fcpTestTrap` to the
    destination from this admin, as a trap or an inform as it is set.

    Args:
        id (str):
        node (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SnmpTestResult]
     """


    kwargs = _get_kwargs(
        id=id,
node=node,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    node: str | Unset = UNSET,

) -> ErrorResponse | SnmpTestResult | None:
    """ POST /system/snmp/destinations/{id}/test — send `fcpTestTrap` to the
    destination from this admin, as a trap or an inform as it is set.

    Args:
        id (str):
        node (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SnmpTestResult
     """


    return (await asyncio_detailed(
        id=id,
client=client,
node=node,

    )).parsed
