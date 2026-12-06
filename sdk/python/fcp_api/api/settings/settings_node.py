from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.node_settings_view import NodeSettingsView
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    id: str,
    *,
    service: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["service"] = service


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/system/settings/nodes/{id}".format(id=quote(str(id), safe=""),),
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | NodeSettingsView:
    if response.status_code == 200:
        response_200 = NodeSettingsView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | NodeSettingsView]:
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
    service: str | Unset = UNSET,

) -> Response[ErrorResponse | NodeSettingsView]:
    """ GET /system/settings/nodes/{id} — one node's resolved settings. Its
    kind is the one the admin has seen it run, else `?service=`, else the
    one its values name.

    Args:
        id (str):
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | NodeSettingsView]
     """


    kwargs = _get_kwargs(
        id=id,
service=service,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> ErrorResponse | NodeSettingsView | None:
    """ GET /system/settings/nodes/{id} — one node's resolved settings. Its
    kind is the one the admin has seen it run, else `?service=`, else the
    one its values name.

    Args:
        id (str):
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | NodeSettingsView
     """


    return sync_detailed(
        id=id,
client=client,
service=service,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> Response[ErrorResponse | NodeSettingsView]:
    """ GET /system/settings/nodes/{id} — one node's resolved settings. Its
    kind is the one the admin has seen it run, else `?service=`, else the
    one its values name.

    Args:
        id (str):
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | NodeSettingsView]
     """


    kwargs = _get_kwargs(
        id=id,
service=service,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> ErrorResponse | NodeSettingsView | None:
    """ GET /system/settings/nodes/{id} — one node's resolved settings. Its
    kind is the one the admin has seen it run, else `?service=`, else the
    one its values name.

    Args:
        id (str):
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | NodeSettingsView
     """


    return (await asyncio_detailed(
        id=id,
client=client,
service=service,

    )).parsed
