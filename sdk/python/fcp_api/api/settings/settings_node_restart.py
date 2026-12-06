from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.node_restart_view import NodeRestartView
from typing import cast



def _get_kwargs(
    id: str,

) -> dict[str, Any]:
    

    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/settings/nodes/{id}/restart".format(id=quote(str(id), safe=""),),
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | NodeRestartView:
    if response.status_code == 202:
        response_202 = NodeRestartView.from_dict(response.json())



        return response_202

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | NodeRestartView]:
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

) -> Response[ErrorResponse | NodeRestartView]:
    """ POST /system/settings/nodes/{id}/restart — drain and restart one node
    (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, Q7): its beacon takes the
    request within seconds, it drains with its own drain and exits 0, and
    its supervisor starts it again on the new settings. One node of a kind
    at a time; 404 for a node the admin has not seen, 409 for one that is
    not up or while another of its kind restarts.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | NodeRestartView]
     """


    kwargs = _get_kwargs(
        id=id,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,

) -> ErrorResponse | NodeRestartView | None:
    """ POST /system/settings/nodes/{id}/restart — drain and restart one node
    (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, Q7): its beacon takes the
    request within seconds, it drains with its own drain and exits 0, and
    its supervisor starts it again on the new settings. One node of a kind
    at a time; 404 for a node the admin has not seen, 409 for one that is
    not up or while another of its kind restarts.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | NodeRestartView
     """


    return sync_detailed(
        id=id,
client=client,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,

) -> Response[ErrorResponse | NodeRestartView]:
    """ POST /system/settings/nodes/{id}/restart — drain and restart one node
    (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, Q7): its beacon takes the
    request within seconds, it drains with its own drain and exits 0, and
    its supervisor starts it again on the new settings. One node of a kind
    at a time; 404 for a node the admin has not seen, 409 for one that is
    not up or while another of its kind restarts.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | NodeRestartView]
     """


    kwargs = _get_kwargs(
        id=id,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,

) -> ErrorResponse | NodeRestartView | None:
    """ POST /system/settings/nodes/{id}/restart — drain and restart one node
    (`docs/CONFIGURATION_IN_DATABASE.md` §2.6, Q7): its beacon takes the
    request within seconds, it drains with its own drain and exits 0, and
    its supervisor starts it again on the new settings. One node of a kind
    at a time; 404 for a node the admin has not seen, 409 for one that is
    not up or while another of its kind restarts.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | NodeRestartView
     """


    return (await asyncio_detailed(
        id=id,
client=client,

    )).parsed
